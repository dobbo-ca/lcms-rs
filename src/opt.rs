//! The optimisations of cmsopt.c for 8-bit RGB in and out. They change the output bits, so they are
//! part of the port, in the upstream order.

use crate::budget::Budget;
use crate::curve::Curve;
use crate::interp::{Clut, MAX_CHANNELS, tetrahedral16};
use crate::matrix::{Mat3, Vec3, is_float_identity, is_identity, per};
use crate::num::{c_int, from_8_to_16, from_16_to_8, quantize_val, saturate_word};
use crate::pipeline::{Floats, Kind, Matrix, Pipeline, Sig, Stage, Words};
use crate::{Error, Flags, Intent, Result};
use std::sync::Arc;

/// `PRELINEARIZATION_POINTS`.
const POINTS: u32 = 4096;

/// How a transform computes a pixel.
#[derive(Debug)]
pub(crate) enum Eval {
    Identity,
    /// `FastEvaluateCurves8`: one byte table per channel.
    Curves(Vec<[u8; 256]>),
    /// `MatShaperEval16`.
    Shaper(Shaper),
    /// A resampled CLUT.
    Clut(ClutEval),
    /// The float pipeline, per pixel.
    Pipeline(Pipeline),
}

/// `MatShaper8Data`.
#[derive(Debug)]
pub(crate) struct Shaper {
    /// Per input channel and value: the 1.14 value times each matrix row.
    pub(crate) first: Vec<[[i32; 4]; 256]>,
    /// The offsets, with the rounding.
    pub(crate) off: [i32; 4],
    /// Per output channel: 1.14 to a byte, 16385 entries each.
    pub(crate) second: Vec<u8>,
}

/// Entries of one table of [`Shaper::second`].
pub(crate) const SECOND: usize = 16385;

impl Shaper {
    /// `SetMatShaper`.
    fn new(
        c1: &[Arc<Curve>],
        m: &Mat3,
        off: Option<Vec3>,
        c2: &[Arc<Curve>],
        b: &Budget,
    ) -> Result<Self> {
        // DOUBLE_TO_1FIXED14
        let fixed = |v: f64| c_int((v * 16384.0 + 0.5).floor());
        let mut first = b.vec(3)?;
        for (j, c) in c1.iter().take(3).enumerate() {
            let mut t = [[0; 4]; 256];
            let col = [fixed(m[0][j]), fixed(m[1][j]), fixed(m[2][j])];
            for (i, row) in t.iter_mut().enumerate() {
                // FillFirstShaper
                let y = c.eval_float((i as f64 / 255.0) as f32);
                let v = if f64::from(y) < 131072.0 {
                    fixed(f64::from(y))
                } else {
                    0x7fff_ffff
                };
                for (o, k) in row.iter_mut().zip(col) {
                    *o = k.wrapping_mul(v);
                }
            }
            first.push(t);
        }
        let mut second = b.vec(3 * SECOND)?;
        for c in c2.iter().take(3) {
            for i in 0..SECOND {
                // FillSecondShaper
                let v = c.eval_float((i as f64 / 16384.0) as f32);
                let v = if v < 0.0 { 0.0 } else { v };
                let v = if v > 1.0 { 1.0 } else { v };
                second.push(from_16_to_8(saturate_word(f64::from(v) * 65535.0)));
            }
        }
        if first.len() != 3 || second.len() != 3 * SECOND {
            return Err(Error::Profile("matrix-shaper channels"));
        }
        let off = off.unwrap_or_default().map(|v| fixed(v).wrapping_add(0x2000));
        Ok(Self {
            first,
            off: [off[0], off[1], off[2], 0],
            second,
        })
    }

    #[inline]
    pub(crate) fn pixel(&self, p: [u8; 3]) -> [u8; 3] {
        let [r, g, b] = [0, 1, 2].map(|i| &self.first[i][usize::from(p[i])]);
        [0, 1, 2].map(|c| {
            let l = r[c]
                .wrapping_add(g[c])
                .wrapping_add(b[c])
                .wrapping_add(self.off[c])
                >> 14;
            self.second[c * SECOND + l.clamp(0, 16384) as usize]
        })
    }
}

/// `(node, next node, fraction)` of a byte on one input.
pub(crate) type Node = (u32, u32, i32);

/// A CLUT over bytes: `PrelinEval8`, `PrelinEval16` and the plain resampled CLUT.
#[derive(Debug)]
pub(crate) struct ClutEval {
    pub(crate) clut: Clut,
    /// 3 x 256.
    pub(crate) nodes: Vec<Node>,
    /// The kept curves after the CLUT.
    pub(crate) post: Option<Vec<Arc<Curve>>>,
}

impl ClutEval {
    fn new(
        clut: Clut,
        pre: Option<&[Arc<Curve>]>,
        post: Option<Vec<Arc<Curve>>>,
        b: &Budget,
    ) -> Result<Self> {
        let mut nodes = b.vec(3 * 256)?;
        for i in 0..3 {
            for v in 0..=255 {
                let w = from_8_to_16(v);
                let w = match pre {
                    Some(c) => c[i].eval16(w),
                    None => w,
                };
                nodes.push(clut.locate(i, w));
            }
        }
        Ok(Self { clut, nodes, post })
    }

    /// The 16-bit output of a pixel.
    #[inline]
    pub(crate) fn words(&self, p: [u8; 3]) -> [u16; 3] {
        let at = [0, 1, 2].map(|i| self.nodes[i * 256 + usize::from(p[i])]);
        let base = (at[0].0 + at[1].0 + at[2].0) as usize;
        let mut o = [0; 3];
        tetrahedral16(
            &self.clut.table[base..],
            at.map(|a| a.1 as usize),
            at.map(|a| a.2),
            &mut o,
        );
        if let Some(c) = &self.post {
            for (o, c) in o.iter_mut().zip(c) {
                *o = c.eval16(*o);
            }
        }
        o
    }
}

impl Eval {
    /// One RGB pixel.
    #[inline]
    pub(crate) fn pixel(&self, p: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Identity => p,
            Self::Curves(t) => [0, 1, 2].map(|i| t[i][usize::from(p[i])]),
            Self::Shaper(s) => s.pixel(p),
            Self::Clut(c) => c.words(p).map(from_16_to_8),
            Self::Pipeline(l) => {
                let mut w = [0; MAX_CHANNELS];
                for (o, v) in w.iter_mut().zip(p) {
                    *o = from_8_to_16(v);
                }
                let o = l.eval16(&w);
                [0, 1, 2].map(|i| from_16_to_8(o[i]))
            }
        }
    }
}

/// `_Remove1Op`.
fn remove_one(p: &mut Pipeline, op: Sig) -> bool {
    let n = p.stages.len();
    p.stages.retain(|s| s.implements != op);
    p.stages.len() != n
}

/// `_Remove2Op`.
fn remove_two(p: &mut Pipeline, a: Sig, b: Sig) -> bool {
    let mut any = false;
    let mut i = 0;
    while i + 1 < p.stages.len() {
        if p.stages[i].implements == a && p.stages[i + 1].implements == b {
            p.stages.drain(i..i + 2);
            any = true;
        } else {
            i += 1;
        }
    }
    any
}

/// `_MultiplyMatrix`.
fn multiply_matrix(p: &mut Pipeline) -> bool {
    let mut any = false;
    let mut i = 0;
    while i + 1 < p.stages.len() {
        let (s1, s2) = (&p.stages[i], &p.stages[i + 1]);
        if s1.implements != Sig::Matrix || s2.implements != Sig::Matrix {
            i += 1;
            continue;
        }
        let (Kind::Matrix(m1), Kind::Matrix(m2)) = (&s1.kind, &s2.kind) else {
            return false;
        };
        let (Some(a), Some(b), None, None) = (m1.mat3(), m2.mat3(), m1.off, m2.off) else {
            return false;
        };
        let res = per(&b, &a);
        p.stages.drain(i..i + 2);
        if !is_float_identity(&res) {
            p.stages
                .insert(i, Stage::matrix(Matrix::three(&res, None)));
        }
        any = true;
    }
    any
}

/// `PreOptimize`.
pub(crate) fn pre_optimize(p: &mut Pipeline) {
    loop {
        let mut opt = remove_one(p, Sig::Identity);
        opt |= remove_two(p, Sig::XyzToLab, Sig::LabToXyz);
        opt |= remove_two(p, Sig::LabToXyz, Sig::XyzToLab);
        opt |= remove_two(p, Sig::LabV4ToV2, Sig::LabV2ToV4);
        opt |= remove_two(p, Sig::LabV2ToV4, Sig::LabV4ToV2);
        opt |= multiply_matrix(p);
        if !opt {
            return;
        }
    }
}

/// `_cmsOptimizePipeline` for 8-bit RGB formats.
pub(crate) fn optimize(
    mut p: Pipeline,
    intent: Intent,
    flags: Flags,
    b: &Budget,
) -> Result<Eval> {
    pre_optimize(&mut p);
    if p.stages.is_empty() {
        return Ok(Eval::Identity);
    }
    if flags.contains(Flags::NOOPTIMIZE) {
        return Ok(Eval::Pipeline(p));
    }
    if p.stages.iter().all(|s| matches!(s.kind, Kind::Curves(_))) {
        return join_curves(&p, b);
    }
    if let Some(e) = matrix_shaper(&p, b)? {
        return Ok(e);
    }
    if let Some(e) = compute_linearization(&p, intent, flags, b)? {
        return Ok(e);
    }
    resample(p, intent, flags, b)
}

/// The output of the pipeline for the same value on every input, at every prelinearisation point,
/// as one table per channel.
fn gray_ramp(p: &Pipeline, b: &Budget) -> Result<[Vec<u16>; 3]> {
    let mut t = [
        b.vec(POINTS as usize)?,
        b.vec(POINTS as usize)?,
        b.vec(POINTS as usize)?,
    ];
    for i in 0..POINTS {
        let v = (f64::from(i) / f64::from(POINTS - 1)) as f32;
        let mut f: Floats = [0.0; MAX_CHANNELS];
        f[..3].fill(v);
        let o = p.eval_float(&f);
        for (t, &v) in t.iter_mut().zip(&o) {
            t.push(saturate_word(f64::from(v) * 65535.0));
        }
    }
    Ok(t)
}

/// One table as a curve.
fn curve(t: Vec<u16>, b: &Budget) -> Result<Arc<Curve>> {
    Curve::table(t, b)?.ok_or(Error::Profile("empty curve"))
}

/// `OptimizeByJoiningCurves`, on a pipeline of curves.
fn join_curves(p: &Pipeline, b: &Budget) -> Result<Eval> {
    let mut c = b.vec(3)?;
    for t in gray_ramp(p, b)? {
        c.push(curve(t, b)?);
    }
    if c.iter().all(|c| c.is_linear()) {
        return Ok(Eval::Identity);
    }
    let mut out = b.vec(3)?;
    for c in &c {
        let mut t = [0; 256];
        for (o, v) in t.iter_mut().zip(0..=255) {
            *o = from_16_to_8(c.eval16(from_8_to_16(v)));
        }
        out.push(t);
    }
    Ok(Eval::Curves(out))
}

/// `OptimizeMatrixShaper`.
fn matrix_shaper(p: &Pipeline, b: &Budget) -> Result<Option<Eval>> {
    let kinds = |i: usize| p.stages.get(i).map(|s| &s.kind);
    let (c1, res, off, c2) = match (kinds(0), kinds(1), kinds(2), kinds(3), p.stages.len()) {
        (
            Some(Kind::Curves(c1)),
            Some(Kind::Matrix(m1)),
            Some(Kind::Matrix(m2)),
            Some(Kind::Curves(c2)),
            4,
        ) => {
            let (Some(a), Some(b), None) = (m1.mat3(), m2.mat3(), m1.off) else {
                return Ok(None);
            };
            (c1, per(&b, &a), m2.off, c2)
        }
        (Some(Kind::Curves(c1)), Some(Kind::Matrix(m)), Some(Kind::Curves(c2)), None, 3) => {
            let Some(a) = m.mat3() else {
                return Ok(None);
            };
            (c1, a, m.off, c2)
        }
        _ => return Ok(None),
    };
    if is_identity(&res) && off.is_none() {
        let mut q = Pipeline::new(3, 3)?;
        q.push(Stage::curves(c1.clone()))?;
        q.push(Stage::curves(c2.clone()))?;
        return join_curves(&q, b).map(Some);
    }
    Shaper::new(c1, &res, off, c2, b).map(|s| Some(Eval::Shaper(s)))
}

/// `_cmsReasonableGridpointsByColorspace` for RGB.
fn grid_points(flags: Flags) -> u32 {
    if flags.contains(Flags::HIGHRESPRECALC) {
        49
    } else if flags.contains(Flags::LOWRESPRECALC) {
        17
    } else {
        33
    }
}

/// `cmsStageSampleCLut16bit` with `XFormSampler16`.
fn sample(p: &Pipeline, grid: u32, b: &Budget) -> Result<Clut> {
    let dims = [grid; 3];
    let mut t = b.vec(Clut::size(&dims, 3, 3)?)?;
    for i in 0..grid * grid * grid {
        let mut f: Floats = [0.0; MAX_CHANNELS];
        for (f, c) in f.iter_mut().zip([i / (grid * grid), i / grid % grid, i % grid]) {
            *f = (f64::from(quantize_val(c, grid)) / 65535.0) as f32;
        }
        let o = p.eval_float(&f);
        t.extend(o[..3].iter().map(|&v| saturate_word(f64::from(v) * 65535.0)));
    }
    Clut::new(t, dims, 3, 3, b)
}

/// `FixWhiteMisalignment` and `PatchLUT`: white in gives white out.
fn fix_white(e: &mut ClutEval, pre: Option<&[Arc<Curve>]>, b: &Budget) -> Result<()> {
    for o in e.words([255; 3]) {
        // WhitesAreEqual
        if 0xffff - i32::from(o) > 0xf000 {
            return Ok(());
        }
        if o != 0xffff {
            break;
        }
        // All equal: PatchLUT would change nothing that the check does not see.
    }
    if e.words([255; 3]) == [0xffff; 3] {
        return Ok(());
    }
    let mut index = 0;
    for i in 0..3 {
        let w = match pre {
            Some(c) => c[i].eval16(0xffff),
            None => 0xffff,
        };
        let x = f64::from(w) * f64::from(e.clut.dims[i] - 1) / 65535.0;
        let x0 = x.floor();
        if x - x0 != 0.0 {
            return Ok(());
        }
        index += x0 as usize * e.clut.step[i] as usize;
    }
    let mut white = [0xffff; 3];
    if let Some(c) = &e.post {
        for (w, c) in white.iter_mut().zip(c) {
            *w = c.reverse(b)?.eval16(0xffff);
        }
    }
    if let Some(n) = e.clut.table.get_mut(index..index + 3) {
        n.copy_from_slice(&white);
    }
    Ok(())
}

/// `SlopeLimiting`.
fn slope_limiting(t: &mut [u16]) {
    let n = t.len();
    let at_begin = (n as f64 * 0.02 + 0.5).floor() as usize;
    if at_begin == 0 || n < 2 * at_begin + 1 {
        return;
    }
    let at_end = n - at_begin - 1;
    let (begin, end) = if t[0] > t[n - 1] {
        (65535.0, 0.0)
    } else {
        (0.0, 65535.0)
    };
    let x = at_begin as f64;
    let val = f64::from(t[at_begin]);
    let slope = (val - begin) / x;
    let beta = val - slope * x;
    for (i, v) in t[..at_begin].iter_mut().enumerate() {
        *v = saturate_word(i as f64 * slope + beta);
    }
    let val = f64::from(t[at_end]);
    let slope = (end - val) / x;
    let beta = val - slope * at_end as f64;
    for (i, v) in t.iter_mut().enumerate().skip(at_end) {
        *v = saturate_word(i as f64 * slope + beta);
    }
}

/// The white fix is not done for the absolute colorimetric intent.
fn wants_white_fix(intent: Intent) -> bool {
    intent != Intent::AbsoluteColorimetric
}

/// `OptimizeByComputingLinearization`.
fn compute_linearization(
    p: &Pipeline,
    intent: Intent,
    flags: Flags,
    b: &Budget,
) -> Result<Option<Eval>> {
    if let Some(Kind::Curves(c)) = p.stages.last().map(|s| &s.kind)
        && c.iter().any(|c| c.is_degenerated())
    {
        return Ok(None);
    }
    let mut trans = b.vec(3)?;
    for mut t in gray_ramp(p, b)? {
        slope_limiting(&mut t);
        trans.push(curve(t, b)?);
    }
    if trans
        .iter()
        .any(|c| !c.is_monotonic() || c.is_degenerated())
    {
        return Ok(None);
    }
    let mut reverse = Vec::with_capacity(3);
    for c in &trans {
        reverse.push(c.reverse(b)?);
    }
    let mut q = p.clone();
    q.push_front(Stage::curves(reverse))?;
    let clut = sample(&q, grid_points(flags), b)?;
    let mut e = ClutEval::new(clut, Some(&trans), None, b)?;
    if wants_white_fix(intent) {
        fix_white(&mut e, Some(&trans), b)?;
    }
    Ok(Some(Eval::Clut(e)))
}

/// A curve stage that is not linear everywhere.
fn shaped(s: Option<&Stage>) -> Option<Vec<Arc<Curve>>> {
    match s.map(|s| &s.kind) {
        Some(Kind::Curves(c)) if !c.iter().all(|c| c.is_linear()) => Some(c.clone()),
        _ => None,
    }
}

/// `OptimizeByResampling`.
fn resample(mut p: Pipeline, intent: Intent, flags: Flags, b: &Budget) -> Result<Eval> {
    let mut pre = None;
    if flags.contains(Flags::CLUT_PRE_LINEARIZATION) {
        pre = shaped(p.stages.first());
        if pre.is_some() {
            p.stages.remove(0);
        }
    }
    let mut post = None;
    if flags.contains(Flags::CLUT_POST_LINEARIZATION) {
        post = shaped(p.stages.last());
        if post.is_some() {
            p.stages.pop();
        }
    }
    let clut = sample(&p, grid_points(flags), b)?;
    let mut e = ClutEval::new(clut, pre.as_deref(), post, b)?;
    if wants_white_fix(intent) {
        fix_white(&mut e, pre.as_deref(), b)?;
    }
    Ok(Eval::Clut(e))
}

/// The 16-bit black-in value, kept so the type is used in one place only.
pub(crate) fn _words(_: &Words) {}
