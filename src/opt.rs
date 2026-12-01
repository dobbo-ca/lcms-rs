//! The optimisations of cmsopt.c for 8-bit RGB in and out. They change the output bits, so they are
//! part of the port, in the upstream order.

use crate::budget::Budget;
use crate::curve::Curve;
use crate::interp::{Clut, MAX_CHANNELS};
use crate::matrix::{Mat3, Vec3, is_float_identity, is_identity, per};
use crate::num::{c_int, from_8_to_16, from_16_to_8, quantize_val, saturate_word};
use crate::pipeline::{Floats, Kind, Matrix, Pipeline, Sig, Stage, eval_three};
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
    Pipeline(PipelineEval),
}

/// Entries of one table of [`Shaper::second`].
pub(crate) const SECOND: usize = 16385;

/// `MatShaper8Data`.
#[derive(Debug)]
pub(crate) struct Shaper {
    /// Per input channel and value: the 1.14 value times each matrix row. 3 tables.
    first: Vec<[[i32; 4]; 256]>,
    /// The offsets, with the rounding.
    off: [i32; 4],
    /// 1.14 to a byte, one table per different output curve.
    second: Vec<[u8; SECOND]>,
    /// The table of each output channel.
    which: [usize; 3],
}

/// See [`Shaper::tables`].
pub(crate) type ShaperTables<'a> = (
    &'a [[[i32; 4]; 256]; 3],
    &'a [i32; 4],
    [&'a [u8; SECOND]; 3],
);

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
        // Equal curves share one table, which also keeps more of the cache free.
        let mut second: Vec<[u8; SECOND]> = b.vec(3)?;
        let mut which = [0; 3];
        for (i, (c, w)) in c2.iter().zip(&mut which).enumerate() {
            if i > 0 && Arc::ptr_eq(c, &c2[i - 1]) {
                *w = second.len() - 1;
                continue;
            }
            *w = second.len();
            let mut t = [0; SECOND];
            for (i, o) in t.iter_mut().enumerate() {
                // FillSecondShaper
                let v = c.eval_float((i as f64 / 16384.0) as f32).clamp(0.0, 1.0);
                *o = from_16_to_8(saturate_word(f64::from(v) * 65535.0));
            }
            second.push(t);
        }
        if first.len() != 3 || c2.len() != 3 {
            return Err(Error::Profile("matrix-shaper channels"));
        }
        let off = off
            .unwrap_or_default()
            .map(|v| fixed(v).wrapping_add(0x2000));
        Ok(Self {
            first,
            off: [off[0], off[1], off[2], 0],
            second,
            which,
        })
    }

    /// The input tables, the offsets and the output tables. Always there: `new` makes 3
    /// input tables and gives every channel an output table.
    pub(crate) fn tables(&self) -> Option<ShaperTables<'_>> {
        let mut second = [self.second.first()?; 3];
        for (o, &i) in second.iter_mut().zip(&self.which) {
            *o = self.second.get(i)?;
        }
        Some((self.first.first_chunk()?, &self.off, second))
    }

    /// The function of one pixel.
    #[inline]
    pub(crate) fn pixel(&self) -> impl Fn([u8; 3]) -> [u8; 3] + '_ {
        let tables = self.tables();
        move |p| {
            let Some((first, off, second)) = tables else {
                return p;
            };
            let r = &first[0][usize::from(p[0])];
            let g = &first[1][usize::from(p[1])];
            let b = &first[2][usize::from(p[2])];
            [0, 1, 2].map(|c| {
                let l = r[c]
                    .wrapping_add(g[c])
                    .wrapping_add(b[c])
                    .wrapping_add(off[c])
                    >> 14;
                second[c][l.clamp(0, 16384) as usize]
            })
        }
    }
}

/// A byte on one input of a [`ClutEval`].
#[derive(Debug, Clone, Copy, Default)]
struct Node {
    /// The table offset of the node below.
    base: u32,
    /// The fraction in the high half, the offset to the next node in the low half: in the order of
    /// the keys, the axis with the largest fraction comes last.
    key: u32,
}

/// A CLUT over bytes: `PrelinEval8`, `PrelinEval16` and the plain resampled CLUT.
#[derive(Debug)]
pub(crate) struct ClutEval {
    /// One entry longer than the grid, so that four entries can be read from each node.
    clut: Clut,
    nodes: Box<[[Node; 256]; 3]>,
    /// The kept curves after the CLUT.
    post: Option<Vec<Arc<Curve>>>,
}

impl ClutEval {
    /// `clut` is a grid of 3 inputs and 3 outputs with room for one more entry.
    fn new(
        mut clut: Clut,
        pre: Option<&[Arc<Curve>]>,
        post: Option<Vec<Arc<Curve>>>,
        b: &Budget,
    ) -> Result<Self> {
        clut.table.push(0);
        b.book(size_of::<[[Node; 256]; 3]>())?;
        let mut nodes = Box::new([[Node::default(); 256]; 3]);
        for (i, t) in nodes.iter_mut().enumerate() {
            for (o, v) in t.iter_mut().zip(0..=255) {
                let w = from_8_to_16(v);
                let w = match pre {
                    Some(c) => c[i].eval16(w),
                    None => w,
                };
                let (base, next, rest) = clut.locate(i, w);
                // At most 49 * 49 * 3.
                debug_assert!(next <= 0xffff);
                *o = Node {
                    base,
                    key: (rest as u32) << 16 | next & 0xffff,
                };
            }
        }
        Ok(Self { clut, nodes, post })
    }

    /// Are there curves after the CLUT?
    pub(crate) fn has_post(&self) -> bool {
        self.post.is_some()
    }

    /// The four nodes of a pixel and their weights, which the sum of products of `tetrahedral16`
    /// (cmsintrp.c, cmsopt.c) is, modulo 2^32. The path through the cell goes along the axes in
    /// the order of their fractions, which a sort of the keys gives without a branch.
    #[inline]
    pub(crate) fn path(&self, p: [u8; 3]) -> ([[u16; 4]; 4], [i32; 4]) {
        let x = self.nodes[0][usize::from(p[0])];
        let y = self.nodes[1][usize::from(p[1])];
        let z = self.nodes[2][usize::from(p[2])];
        let (m, n) = (x.key.max(y.key), x.key.min(y.key));
        let (hi, t) = (m.max(z.key), m.min(z.key));
        let (mid, lo) = (n.max(t), n.min(t));
        let i0 = (x.base + y.base + z.base) as usize;
        let i1 = i0 + (hi & 0xffff) as usize;
        let i2 = i1 + (mid & 0xffff) as usize;
        let i3 = i2 + (lo & 0xffff) as usize;
        let node = |i: usize| match self.clut.table.get(i..i + 4) {
            Some(&[a, b, c, d]) => [a, b, c, d],
            // Not reached: every node has 4 entries.
            _ => [0; 4],
        };
        let [r1, r2, r3] = [hi, mid, lo].map(|k| (k >> 16) as i32);
        (
            [node(i0), node(i1), node(i2), node(i3)],
            [-r1, r1 - r2, r2 - r3, r3],
        )
    }

    /// The 16-bit output of a pixel.
    #[inline]
    pub(crate) fn words(&self, p: [u8; 3]) -> [u16; 3] {
        let (n, w) = self.path(p);
        let mut o = [0, 1, 2].map(|c| {
            let [p0, p1, p2, p3] = [0, 1, 2, 3].map(|i| i32::from(n[i][c]));
            let rest = (p0.wrapping_mul(w[0]))
                .wrapping_add(p1.wrapping_mul(w[1]))
                .wrapping_add(p2.wrapping_mul(w[2]))
                .wrapping_add(p3.wrapping_mul(w[3]))
                .wrapping_add(0x8001);
            p0.wrapping_add(rest.wrapping_add(rest >> 16) >> 16) as u16
        });
        if let Some(c) = &self.post {
            for (o, c) in o.iter_mut().zip(c) {
                *o = c.eval16(*o);
            }
        }
        o
    }
}

/// The float pipeline over bytes. The first curves are tables: their input has 256 values.
#[derive(Debug)]
pub(crate) struct PipelineEval {
    first: Vec<[f32; 256]>,
    rest: Pipeline,
}

impl PipelineEval {
    fn new(mut rest: Pipeline, b: &Budget) -> Result<Self> {
        // From16ToFloat
        let input = |v: u8| f32::from(from_8_to_16(v)) / 65535.0;
        let curves = match rest.stages.first().map(|s| &s.kind) {
            Some(Kind::Curves(c)) => Some(c.clone()),
            _ => None,
        };
        let mut first = b.vec(3)?;
        for i in 0..3 {
            let mut t = [0.0; 256];
            for (o, v) in t.iter_mut().zip(0..=255) {
                *o = match curves.as_ref().and_then(|c| c.get(i)) {
                    Some(c) => c.eval_float(input(v)),
                    None => input(v),
                };
            }
            first.push(t);
        }
        if curves.is_some() {
            rest.stages.remove(0);
        }
        Ok(Self { first, rest })
    }

    fn pixel(&self, p: [u8; 3]) -> [u8; 3] {
        let mut f = [0.0; 3];
        for ((o, t), v) in f.iter_mut().zip(&self.first).zip(p) {
            *o = t[usize::from(v)];
        }
        eval_three(&self.rest.stages, f)
            .map(|v| from_16_to_8(saturate_word(f64::from(v) * 65535.0)))
    }
}

impl Eval {
    /// One RGB pixel.
    #[inline]
    pub(crate) fn pixel(&self, p: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Identity => p,
            Self::Curves(t) => [0, 1, 2].map(|i| t[i][usize::from(p[i])]),
            Self::Shaper(s) => s.pixel()(p),
            Self::Clut(c) => c.words(p).map(from_16_to_8),
            Self::Pipeline(l) => l.pixel(p),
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
            p.stages.insert(i, Stage::matrix(Matrix::three(&res, None)));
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
pub(crate) fn optimize(mut p: Pipeline, intent: Intent, flags: Flags, b: &Budget) -> Result<Eval> {
    pre_optimize(&mut p);
    if p.stages.is_empty() {
        return Ok(Eval::Identity);
    }
    if flags.contains(Flags::NOOPTIMIZE) {
        return PipelineEval::new(p, b).map(Eval::Pipeline);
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

/// `cmsStageSampleCLut16bit` with `XFormSampler16`. The table has room for one more entry.
fn sample(p: &Pipeline, grid: u32, b: &Budget) -> Result<Clut> {
    let dims = [grid; 3];
    let mut t = b.vec(Clut::size(&dims, 3, 3)? + 1)?;
    // The first curves see only `grid` values, so each is evaluated once.
    let (curves, rest) = match p.stages.split_first() {
        Some((s, rest)) => match &s.kind {
            Kind::Curves(c) if c.len() == 3 => (Some(c), rest),
            _ => (None, &p.stages[..]),
        },
        None => (None, &p.stages[..]),
    };
    let mut axis: Vec<[f32; 3]> = b.vec(grid as usize)?;
    axis.extend((0..grid).map(|i| {
        let v = (f64::from(quantize_val(i, grid)) / 65535.0) as f32;
        curves.map_or([v; 3], |c| [0, 1, 2].map(|k| c[k].eval_float(v)))
    }));
    for x in &axis {
        for y in &axis {
            for z in &axis {
                let o = eval_three(rest, [x[0], y[1], z[2]]);
                t.extend(o.map(|v| saturate_word(f64::from(v) * 65535.0)));
            }
        }
    }
    Clut::new(t, dims, 3, 3, b)
}

/// `FixWhiteMisalignment` and `PatchLUT`: white in gives white out.
fn fix_white(e: &mut ClutEval, pre: Option<&[Arc<Curve>]>, b: &Budget) -> Result<()> {
    // WhitesAreEqual: the first channel that differs decides, and a very large difference counts
    // as equal.
    match e.words([255; 3]).into_iter().find(|&o| o != 0xffff) {
        None => return Ok(()),
        Some(o) if 0xffff - i32::from(o) > 0xf000 => return Ok(()),
        Some(_) => {}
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::tetrahedral16;
    use crate::simd;

    fn random(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    /// The byte CLUT against `tetrahedral16`, with random tables and curves.
    #[test]
    fn words_equal_the_reference() {
        // The SIMD kernels of this host, which has at least one (AVX2 or NEON) in CI.
        let tiers: Vec<_> = simd::kernels().into_iter().flatten().collect();
        assert!(!tiers.is_empty());
        let b = Budget::new(1 << 26);
        let mut s = 88_172_645_463_325_252;
        for grid in [2, 3, 17, 33, 49] {
            let n = grid * grid * grid * 3;
            let mut t = b.vec(n as usize + 1).unwrap();
            for _ in 0..n {
                // Random, with many extreme values.
                let v = random(&mut s);
                t.push(match v >> 60 {
                    0..4 => 0,
                    4..8 => 0xffff,
                    _ => v as u16,
                });
            }
            let clut = Clut::new(t, [grid; 3], 3, 3, &b).unwrap();
            let ramp = |k: u16| curve((0..=255).map(|v| v * 257 / k).collect(), &b).unwrap();
            let curves = [ramp(1), ramp(2), ramp(3)];
            for pre in [None, Some(&curves[..])] {
                let e = ClutEval::new(clut.clone(), pre, None, &b).unwrap();
                for k in 0..20_000 {
                    let v = random(&mut s);
                    let p = if k < 256 {
                        [k as u8; 3]
                    } else {
                        [v as u8, (v >> 8) as u8, (v >> 16) as u8]
                    };
                    let at = [0, 1, 2].map(|i| {
                        let w = from_8_to_16(p[i]);
                        clut.locate(i, pre.map_or(w, |c| c[i].eval16(w)))
                    });
                    let base = at.iter().map(|a| a.0 as usize).sum::<usize>();
                    let mut want = [0; 3];
                    let step = at.map(|a| a.1 as usize);
                    tetrahedral16(&clut.table[base..], step, at.map(|a| a.2), &mut want);
                    assert_eq!(e.words(p), want, "{grid} {p:?}");
                    let [r, g, b] = want.map(from_16_to_8);
                    for &tier in &tiers {
                        let mut rgb = p;
                        assert!(simd::clut::<3>(tier, &e, [0, 1, 2], &mut rgb));
                        assert_eq!(rgb, [r, g, b], "{tier:?} {grid} {p:?}");
                        let mut argb = [k as u8, p[2], p[1], p[0]];
                        assert!(simd::clut::<4>(tier, &e, [3, 2, 1], &mut argb));
                        assert_eq!(argb, [k as u8, b, g, r], "{tier:?} {grid} {p:?}");
                    }
                }
            }
        }
        println!("CLUT kernels tested: {tiers:?}");
    }

    /// The SIMD matrix-shaper against the scalar one, with matrices that clip and wrap.
    #[test]
    fn shaper_kernels_agree() {
        let b = Budget::new(1 << 24);
        let mut s = 88_172_645_463_325_252;
        let table = |g: f64| {
            let t = (0..256).map(|i| saturate_word((f64::from(i) / 255.0).powf(g) * 65535.0));
            curve(t.collect(), &b).unwrap()
        };
        let c1 = [table(2.2), table(1.0), table(0.4)];
        let same = table(0.45);
        for (k, c2) in [
            (1.0, [&same, &same, &same]),
            (9.0, [&c1[0], &same, &same]),
            (1e6, [&same, &c1[2], &c1[0]]),
        ] {
            let m = [
                [0.9 * k, -0.3, 0.4],
                [0.1, 0.8 * k, -0.2 * k],
                [-0.5 * k, 0.3, 0.9],
            ];
            for off in [None, Some([0.02, -0.03, 0.5])] {
                let e = Shaper::new(&c1, &m, off, &c2.map(Arc::clone), &b).unwrap();
                let f = e.pixel();
                for _ in 0..20_000 {
                    let v = random(&mut s);
                    let p = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
                    let mut rgb = p;
                    assert!(simd::shaper::<3>(simd::detected(), &e, [0, 1, 2], &mut rgb));
                    assert_eq!(rgb, f(p), "{p:?}");
                    let mut rgba = [p[0], p[1], p[2], 7];
                    assert!(simd::shaper::<4>(
                        simd::detected(),
                        &e,
                        [0, 1, 2],
                        &mut rgba
                    ));
                    let [r, g, b] = rgb;
                    assert_eq!(rgba, [r, g, b, 7]);
                }
            }
        }
    }
}
