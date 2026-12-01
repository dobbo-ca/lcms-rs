//! Pipelines from profiles: the tag choice of cmsio1.c and `DefaultICCintents` of cmscnvrt.c.

use crate::blackpoint;
use crate::budget::{Budget, SMALL};
use crate::curve::Curve;
use crate::matrix::{D50, IDENTITY, Mat3, Vec3, inverse};
use crate::pipeline::{MAX_XYZ, Matrix, Pipeline, Stage};
use crate::profile::{
    A2B0, A2B1, A2B2, B2A0, B2A1, B2A2, B2D, CLASS_ABSTRACT, CLASS_DISPLAY, COLORANTS, CURVES, D2B,
    GRAY, LAB, Profile, T_LUT16, WHITE, XYZ,
};
use crate::{Error, Intent, Result};
use std::array::from_fn;
use std::sync::Arc;

/// `Device2PCS16`, `PCS2Device16`.
pub(crate) const DEVICE_TO_PCS: [u32; 4] = [A2B0, A2B1, A2B2, A2B1];
pub(crate) const PCS_TO_DEVICE: [u32; 4] = [B2A0, B2A1, B2A2, B2A1];

const V4: u32 = 0x0400_0000;
const MPE: Error = Error::Unsupported("multiProcessElements");

/// A profile in a chain.
#[derive(Clone, Copy)]
pub(crate) enum Link<'a> {
    Icc(&'a Profile),
    /// `cmsCreateLab2Profile`, `cmsCreateLab4Profile`.
    Lab2,
    Lab4,
}

impl Link<'_> {
    pub(crate) fn class(&self) -> u32 {
        match self {
            Self::Icc(p) => p.class,
            _ => CLASS_ABSTRACT,
        }
    }

    pub(crate) fn space(&self) -> u32 {
        match self {
            Self::Icc(p) => p.space,
            _ => LAB,
        }
    }

    pub(crate) fn pcs(&self) -> u32 {
        match self {
            Self::Icc(p) => p.pcs,
            _ => LAB,
        }
    }

    fn version(&self) -> u32 {
        match self {
            Self::Icc(p) => p.version,
            Self::Lab2 => 0x0210_0000,
            Self::Lab4 => 0x0430_0000,
        }
    }
}

/// Turns "lcms2 fails here" into `None`. The errors that lcms2 does not have stay errors.
pub(crate) fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Error::Profile(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `cmsIsCLUT` as input; none of the classes in use is a device link.
pub(crate) fn is_clut(p: &Profile, tags: &[u32; 4], intent: Intent) -> bool {
    p.has(tags[intent as usize])
}

/// `cmsIsIntentSupported` as input.
pub(crate) fn is_intent_supported(p: &Profile, intent: Intent) -> bool {
    is_clut(p, &DEVICE_TO_PCS, intent) || p.is_matrix_shaper()
}

pub(crate) fn is_v4(p: &Profile) -> bool {
    p.version >= V4
}

/// `_cmsReadMediaWhitePoint`.
fn media_white(p: &Profile) -> Vec3 {
    match p.xyz(WHITE) {
        Some(w) if is_v4(p) || p.class != CLASS_DISPLAY => w,
        _ => D50,
    }
}

/// `ReadICCMatrixRGB2XYZ`.
fn colorants(p: &Profile) -> Result<Mat3> {
    let c = COLORANTS.map(|t| p.xyz(t));
    let [Some(r), Some(g), Some(b)] = c else {
        return Err(Error::Profile("colorants"));
    };
    Ok([[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]])
}

/// The three curve tags. Tags that share their data share the curve.
fn shapes(p: &Profile, b: &Budget) -> Result<Vec<Arc<Curve>>> {
    let mut v: Vec<Arc<Curve>> = Vec::with_capacity(3);
    for t in CURVES {
        let c = match v.last() {
            Some(c) if p.share_data(CURVES[v.len() - 1], t) => c.clone(),
            _ => p.curve(t, b)?.ok_or(Error::Profile("curve tag"))?,
        };
        v.push(c);
    }
    Ok(v)
}

/// The inverses of `curves`. Equal curves stay shared.
fn reversed(curves: &[Arc<Curve>], b: &Budget) -> Result<Vec<Arc<Curve>>> {
    let mut v: Vec<Arc<Curve>> = Vec::with_capacity(3);
    for (i, c) in curves.iter().enumerate() {
        let r = match (v.last(), i.checked_sub(1).and_then(|k| curves.get(k))) {
            (Some(r), Some(before)) if Arc::ptr_eq(before, c) => r.clone(),
            _ => c.reverse(b)?,
        };
        v.push(r);
    }
    Ok(v)
}

fn scaled(m: &Mat3, k: f64) -> Mat3 {
    m.map(|r| r.map(|v| v * k))
}

/// The LUT tag of `intent`, or of the perceptual one.
fn pick(p: &Profile, tags: &[u32; 4], intent: Intent) -> Option<u32> {
    let t = tags[intent as usize];
    if p.has(t) {
        Some(t)
    } else {
        p.has(tags[0]).then_some(tags[0])
    }
}

/// `_cmsReadInputLUT`.
fn input_lut(p: &Profile, intent: Intent, b: &Budget) -> Result<Pipeline> {
    if p.has(D2B[intent as usize]) {
        return Err(MPE);
    }
    if let Some(tag) = pick(p, &DEVICE_TO_PCS, intent) {
        let (mut lut, ty) = p.lut(tag, b)?;
        if ty == T_LUT16 && p.pcs == LAB {
            if p.space == LAB {
                lut.push_front(Stage::lab_v4_to_v2())?;
            }
            lut.push(Stage::lab_v2_to_v4())?;
        }
        return Ok(lut);
    }
    if p.space == GRAY {
        return Err(Error::Unsupported("gray profile"));
    }
    // BuildRGBInputMatrixShaper
    let m = scaled(&colorants(p)?, 1.0 / MAX_XYZ);
    let mut lut = Pipeline::new(3, 3)?;
    lut.push(Stage::curves(shapes(p, b)?))?;
    lut.push(Stage::matrix(Matrix::three(&m, None)))?;
    if p.pcs == LAB {
        lut.push(Stage::xyz_to_lab())?;
    }
    Ok(lut)
}

/// `_cmsReadOutputLUT`.
fn output_lut(p: &Profile, intent: Intent, b: &Budget) -> Result<Pipeline> {
    if p.has(B2D[intent as usize]) {
        return Err(MPE);
    }
    if let Some(tag) = pick(p, &PCS_TO_DEVICE, intent) {
        let (mut lut, ty) = p.lut(tag, b)?;
        if p.pcs == LAB {
            lut.make_trilinear();
            if ty == T_LUT16 {
                lut.push_front(Stage::lab_v4_to_v2())?;
                if p.space == LAB {
                    lut.push(Stage::lab_v2_to_v4())?;
                }
            }
        }
        return Ok(lut);
    }
    if p.space == GRAY {
        return Err(Error::Unsupported("gray profile"));
    }
    // BuildRGBOutputMatrixShaper
    let inv = inverse(&colorants(p)?).ok_or(Error::Profile("singular colorants"))?;
    let m = scaled(&inv, MAX_XYZ);
    let curves = reversed(&shapes(p, b)?, b)?;
    let mut lut = Pipeline::new(3, 3)?;
    if p.pcs == LAB {
        lut.push(Stage::lab_to_xyz())?;
    }
    lut.push(Stage::matrix(Matrix::three(&m, None)))?;
    lut.push(Stage::curves(curves))?;
    Ok(lut)
}

/// `_cmsReadDevicelinkLUT` of the two Lab profiles: an identity, which the v2 profile keeps as
/// `mft2`, between the two Lab encodings.
fn lab_lut(link: &Link<'_>) -> Result<Pipeline> {
    let mut lut = Pipeline::new(3, 3)?;
    if matches!(link, Link::Lab2) {
        lut.push(Stage::lab_v4_to_v2())?;
        lut.push(Stage::identity())?;
        lut.push(Stage::lab_v2_to_v4())?;
    } else {
        lut.push(Stage::identity())?;
    }
    Ok(lut)
}

/// `ComputeBlackPointCompensation`.
fn black_compensation(black_in: &Vec3, black_out: &Vec3) -> (Mat3, Vec3) {
    let t: Vec3 = from_fn(|i| black_in[i] - D50[i]);
    let scale = from_fn(|i| (black_out[i] - D50[i]) / t[i]);
    let off = from_fn(|i| -D50[i] * (black_out[i] - black_in[i]) / t[i]);
    (diagonal(scale), off)
}

fn diagonal([x, y, z]: Vec3) -> Mat3 {
    [[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, z]]
}

/// `ComputeConversion`, with the observer fully adapted (the lcms2 default).
fn conversion(
    from: &Link<'_>,
    to: &Link<'_>,
    intent: Intent,
    bpc: bool,
    b: &Budget,
) -> Result<(Mat3, Vec3)> {
    let (mut m, mut off) = (IDENTITY, [0.0; 3]);
    if let (Link::Icc(from), Link::Icc(to)) = (from, to) {
        if intent == Intent::AbsoluteColorimetric {
            let (i, o) = (media_white(from), media_white(to));
            m = diagonal(from_fn(|k| i[k] / o[k]));
        } else if bpc {
            let i = blackpoint::detect(from, intent, b)?;
            let o = blackpoint::detect_destination(to, intent, b)?;
            if i != o {
                (m, off) = black_compensation(&i, &o);
            }
        }
    }
    Ok((m, off.map(|v| v / MAX_XYZ)))
}

/// `IsEmptyLayer`.
fn is_empty_layer(m: &Mat3, off: &Vec3) -> bool {
    let mut diff = 0.0;
    for (a, i) in m.iter().flatten().zip(IDENTITY.iter().flatten()) {
        diff += (a - i).abs();
    }
    for v in off {
        diff += v.abs();
    }
    diff < 0.002
}

/// `AddConversion`.
fn add_conversion(p: &mut Pipeline, from: u32, to: u32, m: &Mat3, off: &Vec3) -> Result<()> {
    let layer = || (!is_empty_layer(m, off)).then(|| Stage::matrix(Matrix::three(m, Some(*off))));
    match (from, to) {
        (XYZ, XYZ) => {
            if let Some(s) = layer() {
                p.push(s)?;
            }
        }
        (XYZ, LAB) => {
            if let Some(s) = layer() {
                p.push(s)?;
            }
            p.push(Stage::xyz_to_lab())?;
        }
        (LAB, XYZ) => {
            p.push(Stage::lab_to_xyz())?;
            if let Some(s) = layer() {
                p.push(s)?;
            }
        }
        (LAB, LAB) => {
            if let Some(s) = layer() {
                p.push(Stage::lab_to_xyz())?;
                p.push(s)?;
                p.push(Stage::xyz_to_lab())?;
            }
        }
        (a, b) if a == b && a != XYZ && a != LAB => {}
        _ => return Err(Error::Profile("colour space mismatch")),
    }
    Ok(())
}

/// `ColorSpaceIsCompatible`, for the spaces in use.
fn compatible(a: u32, b: u32) -> bool {
    a == b || (a == XYZ && b == LAB) || (a == LAB && b == XYZ)
}

/// `_cmsLinkProfiles` and `DefaultICCintents`. One entry per profile; `bpc` is the caller's flag.
pub(crate) fn link(chain: &[(Link<'_>, Intent)], bpc: bool, b: &Budget) -> Result<Pipeline> {
    // The stage lists of the chain.
    b.book(32 * SMALL)?;
    let mut result = Pipeline::new(0, 0)?;
    let Some((first, _)) = chain.first() else {
        return Err(Error::Profile("no profiles"));
    };
    let mut current = first.space();
    for (i, (l, intent)) in chain.iter().enumerate() {
        let bpc = match intent {
            Intent::AbsoluteColorimetric => false,
            Intent::Perceptual | Intent::Saturation if l.version() >= V4 => true,
            _ => bpc,
        };
        let device_link = l.class() == CLASS_ABSTRACT;
        let input = if i == 0 && !device_link {
            true
        } else {
            current != XYZ && current != LAB
        };
        let (space_in, space_out) = if input || device_link {
            (l.space(), l.pcs())
        } else {
            (l.pcs(), l.space())
        };
        if !compatible(space_in, current) {
            return Err(Error::Profile("colour space mismatch"));
        }
        let prev = i.checked_sub(1).and_then(|k| chain.get(k)).map(|(l, _)| l);
        let lut = match l {
            Link::Icc(p) if input => input_lut(p, *intent, b)?,
            Link::Icc(p) => {
                let lut = output_lut(p, *intent, b)?;
                let (m, off) = match prev {
                    Some(from) => conversion(from, l, *intent, bpc, b)?,
                    None => (IDENTITY, [0.0; 3]),
                };
                add_conversion(&mut result, current, space_in, &m, &off)?;
                lut
            }
            lab => {
                add_conversion(&mut result, current, space_in, &IDENTITY, &[0.0; 3])?;
                lab_lut(lab)?
            }
        };
        result.cat(lut)?;
        current = space_out;
    }
    Ok(result)
}
