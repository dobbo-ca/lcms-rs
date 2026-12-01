//! Profiles: header and tag directory (cmsio0.c), tag types (cmstypes.c), and the built-in sRGB
//! profile (cmsvirt.c).
//!
//! As in lcms2, parsing reads the header and the directory only. Tags are read when a transform
//! needs them, so a damaged tag that no transform reads does no harm.

use crate::budget::{Budget, SMALL};
use crate::curve::Curve;
use crate::interp::{Clut, MAX_CHANNELS};
use crate::io::Io;
use crate::matrix::{D50, Mat3, Vec3, is_identity, rgb_to_xyz};
use crate::num::from_8_to_16;
use crate::pipeline::{Matrix, Pipeline, Stage};
use crate::{Error, Limits, Result};
use std::sync::Arc;

const fn sig(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// Colour spaces.
pub(crate) const RGB: u32 = sig(b"RGB ");
pub(crate) const GRAY: u32 = sig(b"GRAY");
pub(crate) const XYZ: u32 = sig(b"XYZ ");
pub(crate) const LAB: u32 = sig(b"Lab ");
/// Device classes.
pub(crate) const CLASS_DISPLAY: u32 = sig(b"mntr");
pub(crate) const CLASS_LINK: u32 = sig(b"link");
pub(crate) const CLASS_ABSTRACT: u32 = sig(b"abst");
pub(crate) const CLASS_NAMED: u32 = sig(b"nmcl");
/// Tags.
pub(crate) const A2B0: u32 = sig(b"A2B0");
pub(crate) const A2B1: u32 = sig(b"A2B1");
pub(crate) const A2B2: u32 = sig(b"A2B2");
pub(crate) const B2A0: u32 = sig(b"B2A0");
pub(crate) const B2A1: u32 = sig(b"B2A1");
pub(crate) const B2A2: u32 = sig(b"B2A2");
pub(crate) const D2B: [u32; 4] = [sig(b"D2B0"), sig(b"D2B1"), sig(b"D2B2"), sig(b"D2B3")];
pub(crate) const B2D: [u32; 4] = [sig(b"B2D0"), sig(b"B2D1"), sig(b"B2D2"), sig(b"B2D3")];
pub(crate) const COLORANTS: [u32; 3] = [sig(b"rXYZ"), sig(b"gXYZ"), sig(b"bXYZ")];
pub(crate) const CURVES: [u32; 3] = [sig(b"rTRC"), sig(b"gTRC"), sig(b"bTRC")];
pub(crate) const GRAY_TRC: u32 = sig(b"kTRC");
pub(crate) const WHITE: u32 = sig(b"wtpt");
/// Tag types.
const T_CURV: u32 = sig(b"curv");
const T_PARA: u32 = sig(b"para");
const T_XYZ: u32 = sig(b"XYZ ");
pub(crate) const T_LUT8: u32 = sig(b"mft1");
pub(crate) const T_LUT16: u32 = sig(b"mft2");
const T_A2B: u32 = sig(b"mAB ");
const T_B2A: u32 = sig(b"mBA ");
/// `cmsCorbisBrokenXYZtype`, `cmsMonacoBrokenCurveType`.
const T_CORBIS_XYZ: u32 = 0x17A5_05B8;
const T_MONACO_CURVE: u32 = 0x9478_EE00;

/// `MAX_TABLE_TAG`.
const MAX_TAGS: u32 = 100;

/// An ICC profile.
#[derive(Debug, Clone)]
pub struct Profile {
    pub(crate) class: u32,
    pub(crate) space: u32,
    pub(crate) pcs: u32,
    /// `cmsGetEncodedICCversion`.
    pub(crate) version: u32,
    body: Body,
}

#[derive(Debug, Clone)]
enum Body {
    File { data: Vec<u8>, tags: Vec<Tag> },
    Srgb { colorants: Mat3, curve: Arc<Curve> },
}

#[derive(Debug, Clone, Copy)]
struct Tag {
    sig: u32,
    offset: u32,
    size: u32,
    /// The signature of the last earlier tag with the same data, or 0.
    linked: u32,
}

impl Profile {
    /// Reads the header and the tag directory of an ICC profile, and keeps a copy of `data`.
    ///
    /// # Errors
    ///
    /// [`Error::ProfileSize`] if `data` is longer than `limits.max_profile`,
    /// [`Error::AllocLimit`] if the copy does not fit in `limits.max_alloc`, and
    /// [`Error::Profile`] if lcms2 does not open it.
    pub fn parse(data: &[u8], limits: &Limits) -> Result<Self> {
        if data.len() > limits.max_profile || u32::try_from(data.len()).is_err() {
            return Err(Error::ProfileSize);
        }
        let b = Budget::new(limits.max_alloc);
        let mut p = Self::read_header(data, &b)?.ok_or(Error::Profile("header"))?;
        if let Body::File { data: d, .. } = &mut p.body {
            *d = b.vec(data.len())?;
            d.extend_from_slice(data);
        }
        Ok(p)
    }

    /// `_cmsReadHeader`. `None` if lcms2 rejects it.
    fn read_header(data: &[u8], b: &Budget) -> Result<Option<Self>> {
        let Some(h) = data.get(..128) else {
            return Ok(None);
        };
        let word = |at: usize| u32::from_be_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        if word(36) != sig(b"acsp") {
            return Ok(None);
        }
        // _validatedVersion
        let minor = (h[9] & 0xf0).min(0x90) | (h[9] & 0x0f).min(0x09);
        let version = u32::from_be_bytes([h[8].min(9), minor, 0, 0]);
        let size = word(0).min(data.len() as u32);
        let mut io = Io::new(&data[128..]);
        let Some(count) = io.u32() else {
            return Ok(None);
        };
        if count > MAX_TAGS {
            return Ok(None);
        }
        let mut tags: Vec<Tag> = b.vec(count as usize)?;
        for _ in 0..count {
            let (Some(sig), Some(offset), Some(len)) = (io.u32(), io.u32(), io.u32()) else {
                return Ok(None);
            };
            if offset.checked_add(len).is_none_or(|end| end > size) {
                continue;
            }
            let linked = tags
                .iter()
                .rfind(|t| t.offset == offset && t.size == len)
                .map_or(0, |t| t.sig);
            tags.push(Tag {
                sig,
                offset,
                size: len,
                linked,
            });
        }
        Ok(Some(Self {
            class: word(12),
            space: word(16),
            pcs: word(20),
            version,
            body: Body::File {
                data: Vec::new(),
                tags,
            },
        }))
    }

    /// The built-in sRGB profile, `cmsCreate_sRGBProfile`.
    ///
    /// # Errors
    ///
    /// [`Error::AllocLimit`] if its 8 KiB table does not fit in `limits.max_alloc`.
    pub fn srgb(limits: &Limits) -> Result<Self> {
        Self::srgb_in(&Budget::new(limits.max_alloc))
    }

    pub(crate) fn srgb_in(b: &Budget) -> Result<Self> {
        let p = [
            2.4,
            1.0 / 1.055,
            0.055 / 1.055,
            1.0 / 12.92,
            0.04045,
            0.0,
            0.0,
        ];
        let colorants = rgb_to_xyz((0.3127, 0.3290), [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)])
            .ok_or(Error::Profile("sRGB"))?;
        Ok(Self {
            class: CLASS_DISPLAY,
            space: RGB,
            pcs: XYZ,
            version: 0x0430_0000,
            body: Body::Srgb {
                colorants,
                curve: Curve::parametric(4, p, b)?,
            },
        })
    }

    /// `cmsIsTag`.
    pub(crate) fn has(&self, sig: u32) -> bool {
        match &self.body {
            Body::File { tags, .. } => tags.iter().any(|t| t.sig == sig),
            Body::Srgb { .. } => sig == WHITE || COLORANTS.contains(&sig) || CURVES.contains(&sig),
        }
    }

    /// `cmsIsMatrixShaper`.
    pub(crate) fn is_matrix_shaper(&self) -> bool {
        match self.space {
            GRAY => self.has(GRAY_TRC),
            RGB => COLORANTS.iter().chain(&CURVES).all(|&t| self.has(t)),
            _ => false,
        }
    }

    /// `_cmsSearchTag`, with the links followed.
    fn resolve(&self, sig: u32) -> Option<&Tag> {
        let Body::File { tags, .. } = &self.body else {
            return None;
        };
        let find = |s: u32| tags.iter().find(|t| t.sig == s);
        let mut t = find(sig)?;
        // A link goes to the first tag of an earlier entry's signature, so this ends.
        while t.linked != 0 {
            t = find(t.linked)?;
        }
        Some(t)
    }

    /// Have two tags of the same kind the same data?
    pub(crate) fn share_data(&self, a: u32, b: u32) -> bool {
        match (self.resolve(a), self.resolve(b)) {
            (Some(a), Some(b)) => a.offset == b.offset && a.size == b.size,
            _ => false,
        }
    }

    /// The type and the reader (after the type base) of a tag: the part of `cmsReadTag` before
    /// the type handler. `None` if lcms2 does not read it.
    fn open(&self, sig: u32, types: &[u32]) -> Option<(u32, Io<'_>)> {
        let Body::File { data, .. } = &self.body else {
            return None;
        };
        let t = self.resolve(sig)?;
        if t.size < 8 {
            return None;
        }
        let mut io = Io::new(data);
        io.seek(t.offset)?;
        let ty = io.type_base()?;
        (ty != 0 && types.contains(&ty)).then_some((ty, io))
    }

    /// An `XYZ ` tag.
    pub(crate) fn xyz(&self, sig: u32) -> Option<Vec3> {
        if let Body::Srgb { colorants, .. } = &self.body {
            if sig == WHITE {
                return Some(D50);
            }
            let i = COLORANTS.iter().position(|&c| c == sig)?;
            return Some(colorants.map(|r| r[i]));
        }
        let (_, mut io) = self.open(sig, &[T_XYZ, T_CORBIS_XYZ])?;
        io.s15f16s()
    }

    /// A tone curve tag. `None` if lcms2 does not read it.
    pub(crate) fn curve(&self, sig: u32, b: &Budget) -> Result<Option<Arc<Curve>>> {
        if let Body::Srgb { curve, .. } = &self.body {
            return Ok(CURVES.contains(&sig).then(|| curve.clone()));
        }
        let types: &[u32] = if sig == GRAY_TRC {
            &[T_CURV, T_PARA]
        } else {
            &[T_CURV, T_PARA, T_MONACO_CURVE]
        };
        match self.open(sig, types) {
            None => Ok(None),
            Some((T_PARA, mut io)) => read_para(&mut io, b),
            Some((_, mut io)) => read_curv(&mut io, b),
        }
    }

    /// A LUT tag, and its type. [`Error::Profile`] if lcms2 does not read it.
    pub(crate) fn lut(&self, sig: u32, b: &Budget) -> Result<(Pipeline, u32)> {
        let a2b = matches!(sig, A2B0 | A2B1 | A2B2);
        let types = [T_LUT16, if a2b { T_A2B } else { T_B2A }, T_LUT8];
        let (ty, mut io) = self.open(sig, &types).ok_or(Error::Profile("LUT tag"))?;
        // The stage lists: at most 5 stages of 15 curves.
        b.book(16 * SMALL)?;
        let p = match ty {
            T_LUT8 => read_lut8(&mut io, b)?,
            T_LUT16 => read_lut16(&mut io, b)?,
            _ => read_lut_ab(&mut io, a2b, b)?,
        };
        Ok((p, ty))
    }
}

/// `Type_Curve_Read`.
fn read_curv(io: &mut Io, b: &Budget) -> Result<Option<Arc<Curve>>> {
    let gamma = |g: f64| Curve::parametric(1, [g, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], b).map(Some);
    match io.u32() {
        None => Ok(None),
        Some(0) => gamma(1.0),
        // _cms8Fixed8toDouble
        Some(1) => io.u16().map_or(Ok(None), |v| gamma(f64::from(v) / 256.0)),
        Some(n @ 2..=0x7fff) => match read_words(io, n as usize, b)? {
            None => Ok(None),
            Some(t) => Curve::table(t, b),
        },
        Some(_) => Ok(None),
    }
}

/// `Type_ParametricCurve_Read`.
fn read_para(io: &mut Io, b: &Budget) -> Result<Option<Arc<Curve>>> {
    const PARAMS: [usize; 5] = [1, 3, 4, 5, 7];
    let (Some(ty), Some(_reserved)) = (io.u16(), io.u16()) else {
        return Ok(None);
    };
    let Some(&n) = PARAMS.get(usize::from(ty)) else {
        return Ok(None);
    };
    let mut p = [0.0; 7];
    for v in &mut p[..n] {
        let Some(x) = io.s15f16() else {
            return Ok(None);
        };
        *v = x;
    }
    Curve::parametric(i32::from(ty) + 1, p, b).map(Some)
}

/// `n` big-endian words. `None` if they are not there; the size is checked before the allocation.
fn read_words(io: &mut Io, n: usize, b: &Budget) -> Result<Option<Vec<u16>>> {
    let Some(s) = n.checked_mul(2).and_then(|n| io.bytes(n)) else {
        return Ok(None);
    };
    let mut v = b.vec(n)?;
    v.extend(s.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)));
    Ok(Some(v))
}

/// `n` bytes as words.
fn read_bytes(io: &mut Io, n: usize, b: &Budget) -> Result<Option<Vec<u16>>> {
    let Some(s) = io.bytes(n) else {
        return Ok(None);
    };
    let mut v = b.vec(n)?;
    v.extend(s.iter().map(|&c| from_8_to_16(c)));
    Ok(Some(v))
}

/// [`read_words`] or [`read_bytes`].
type ReadTable = fn(&mut Io, usize, &Budget) -> Result<Option<Vec<u16>>>;

const SHORT: Error = Error::Profile("LUT data");

/// The head of `mft1` and `mft2`: inputs, outputs, grid, matrix.
fn read_lut_head(io: &mut Io) -> Option<(usize, usize, u8, [f64; 9])> {
    let head = (usize::from(io.u8()?), usize::from(io.u8()?), io.u8()?);
    io.u8()?;
    Some((head.0, head.1, head.2, io.s15f16s()?))
}

/// The pipeline with the head's matrix.
fn start_lut(inputs: usize, outputs: usize, m: &[f64; 9]) -> Result<Pipeline> {
    if inputs == 0 || outputs == 0 {
        return Err(Error::Profile("LUT channels"));
    }
    let mut p = Pipeline::new(inputs, outputs)?;
    let m3 = [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]];
    if inputs == 3 && !is_identity(&m3) {
        p.push(Stage::matrix(Matrix::three(&m3, None)))?;
    }
    Ok(p)
}

/// `n` tables of `entries` values.
fn push_tables(
    p: &mut Pipeline,
    io: &mut Io,
    n: usize,
    entries: usize,
    read: ReadTable,
    b: &Budget,
) -> Result<()> {
    let mut c = Vec::with_capacity(n);
    for _ in 0..n {
        let t = read(io, entries, b)?.ok_or(SHORT)?;
        c.push(Curve::table(t, b)?.ok_or(SHORT)?);
    }
    p.push(Stage::curves(c))
}

/// The CLUT of `mft1` and `mft2`: `grid` points on each input, or none.
fn push_clut(
    p: &mut Pipeline,
    io: &mut Io,
    grid: u8,
    (inputs, outputs): (usize, usize),
    read: ReadTable,
    b: &Budget,
) -> Result<()> {
    if grid == 0 {
        return Ok(());
    }
    let dims = [u32::from(grid); 3];
    let n = Clut::size(&dims, inputs, outputs)?;
    let t = read(io, n, b)?.ok_or(SHORT)?;
    p.push(Stage::clut(Clut::new(t, dims, inputs, outputs, b)?))
}

/// `Type_LUT8_Read`.
fn read_lut8(io: &mut Io, b: &Budget) -> Result<Pipeline> {
    let (i, o, grid, m) = read_lut_head(io).ok_or(SHORT)?;
    if grid == 1 {
        return Err(Error::Profile("LUT grid"));
    }
    let mut p = start_lut(i, o, &m)?;
    push_tables(&mut p, io, i, 256, read_bytes, b)?;
    push_clut(&mut p, io, grid, (i, o), read_bytes, b)?;
    push_tables(&mut p, io, o, 256, read_bytes, b)?;
    Ok(p)
}

/// `Type_LUT16_Read`.
fn read_lut16(io: &mut Io, b: &Budget) -> Result<Pipeline> {
    let (i, o, grid, m) = read_lut_head(io).ok_or(SHORT)?;
    let mut p = start_lut(i, o, &m)?;
    let (Some(ie), Some(oe)) = (io.u16(), io.u16()) else {
        return Err(SHORT);
    };
    if ie > 0x7fff || oe > 0x7fff || grid == 1 {
        return Err(Error::Profile("LUT tables"));
    }
    for e in [ie, oe] {
        // Read16bitTables: no table at all, or at least 2 entries.
        if e == 1 {
            return Err(Error::Profile("LUT tables"));
        }
    }
    if ie > 0 {
        push_tables(&mut p, io, i, usize::from(ie), read_words, b)?;
    }
    push_clut(&mut p, io, grid, (i, o), read_words, b)?;
    if oe > 0 {
        push_tables(&mut p, io, o, usize::from(oe), read_words, b)?;
    }
    Ok(p)
}

/// `ReadSetOfCurves`.
fn push_curves(p: &mut Pipeline, io: &mut Io, at: u32, n: usize, b: &Budget) -> Result<()> {
    io.seek(at).ok_or(SHORT)?;
    let mut c = Vec::with_capacity(n);
    for _ in 0..n {
        let curve = match io.type_base() {
            Some(T_CURV) => read_curv(io, b)?,
            Some(T_PARA) => read_para(io, b)?,
            _ => None,
        };
        c.push(curve.ok_or(SHORT)?);
        io.align().ok_or(SHORT)?;
    }
    p.push(Stage::curves(c))
}

/// `ReadCLUT`.
fn push_ab_clut(
    p: &mut Pipeline,
    io: &mut Io,
    at: u32,
    inputs: usize,
    outputs: usize,
    b: &Budget,
) -> Result<()> {
    io.seek(at).ok_or(SHORT)?;
    let grid = io.bytes(MAX_CHANNELS).ok_or(SHORT)?;
    if grid.contains(&1) {
        return Err(Error::Profile("CLUT grid"));
    }
    let precision = io.u8().ok_or(SHORT)?;
    io.bytes(3).ok_or(SHORT)?;
    let dims = [grid[0], grid[1], grid[2]].map(u32::from);
    let n = Clut::size(&dims, inputs, outputs)?;
    let t = match precision {
        1 => read_bytes(io, n, b)?,
        2 => read_words(io, n, b)?,
        _ => None,
    };
    let c = Clut::new(t.ok_or(SHORT)?, dims, inputs, outputs, b)?;
    p.push(Stage::clut(c))
}

/// `ReadMatrix`.
fn push_ab_matrix(p: &mut Pipeline, io: &mut Io, at: u32) -> Result<()> {
    io.seek(at).ok_or(SHORT)?;
    let m: [f64; 9] = io.s15f16s().ok_or(SHORT)?;
    let off: Vec3 = io.s15f16s().ok_or(SHORT)?;
    p.push(Stage::matrix(Matrix {
        rows: 3,
        cols: 3,
        m,
        off: Some(off),
    }))
}

/// `Type_LUTA2B_Read` and `Type_LUTB2A_Read`: the same elements in the opposite order.
fn read_lut_ab(io: &mut Io, a2b: bool, b: &Budget) -> Result<Pipeline> {
    let base = (io.tell() as u32).wrapping_sub(8);
    let (Some(i), Some(o), Some(_pad)) = (io.u8(), io.u8(), io.u16()) else {
        return Err(SHORT);
    };
    let mut offsets = [0; 5];
    for v in &mut offsets {
        *v = io.u32().ok_or(SHORT)?;
    }
    let [ob, omat, om, oc, oa] = offsets;
    let (i, o) = (usize::from(i), usize::from(o));
    if i == 0 || o == 0 {
        return Err(Error::Profile("LUT channels"));
    }
    let mut p = Pipeline::new(i, o)?;
    // The offsets wrap, as the 32-bit sums of the upstream code do.
    let at = |off: u32| base.wrapping_add(off);
    if a2b {
        if oa != 0 {
            push_curves(&mut p, io, at(oa), i, b)?;
        }
        if oc != 0 {
            push_ab_clut(&mut p, io, at(oc), i, o, b)?;
        }
        if om != 0 {
            push_curves(&mut p, io, at(om), o, b)?;
        }
        if omat != 0 {
            push_ab_matrix(&mut p, io, at(omat))?;
        }
        if ob != 0 {
            push_curves(&mut p, io, at(ob), o, b)?;
        }
    } else {
        if ob != 0 {
            push_curves(&mut p, io, at(ob), i, b)?;
        }
        if omat != 0 {
            push_ab_matrix(&mut p, io, at(omat))?;
        }
        if om != 0 {
            push_curves(&mut p, io, at(om), i, b)?;
        }
        if oc != 0 {
            push_ab_clut(&mut p, io, at(oc), i, o, b)?;
        }
        if oa != 0 {
            push_curves(&mut p, io, at(oa), o, b)?;
        }
    }
    Ok(p)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A profile file with the given tags (the data of equal tags is shared).
    pub(crate) fn file(
        version: u8,
        space: &[u8; 4],
        pcs: &[u8; 4],
        tags: &[(&[u8; 4], Vec<u8>)],
    ) -> Vec<u8> {
        let mut out = vec![0u8; 128];
        out[8] = version;
        out[12..16].copy_from_slice(b"mntr");
        out[16..20].copy_from_slice(space);
        out[20..24].copy_from_slice(pcs);
        out[36..40].copy_from_slice(b"acsp");
        out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
        let mut body: Vec<u8> = Vec::new();
        let start = out.len() + 12 * tags.len();
        let mut seen: Vec<(Vec<u8>, usize)> = Vec::new();
        for (s, d) in tags {
            let at = match seen.iter().find(|(x, _)| x == d) {
                Some((_, at)) => *at,
                None => {
                    while !(start + body.len()).is_multiple_of(4) {
                        body.push(0);
                    }
                    let at = start + body.len();
                    body.extend_from_slice(d);
                    seen.push((d.clone(), at));
                    at
                }
            };
            out.extend_from_slice(*s);
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        }
        out.extend_from_slice(&body);
        let n = out.len() as u32;
        out[..4].copy_from_slice(&n.to_be_bytes());
        out
    }

    pub(crate) fn s15(v: f64) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    pub(crate) fn xyz(v: [f64; 3]) -> Vec<u8> {
        let mut d = b"XYZ \0\0\0\0".to_vec();
        v.iter().for_each(|&v| d.extend_from_slice(&s15(v)));
        d
    }

    pub(crate) fn curv(v: &[u16]) -> Vec<u8> {
        let mut d = b"curv\0\0\0\0".to_vec();
        d.extend_from_slice(&(v.len() as u32).to_be_bytes());
        v.iter().for_each(|v| d.extend_from_slice(&v.to_be_bytes()));
        d
    }

    /// A matrix-shaper profile with the sRGB colorants and one curve tag.
    pub(crate) fn shaper(version: u8, trc: Vec<u8>) -> Vec<u8> {
        file(
            version,
            b"RGB ",
            b"XYZ ",
            &[
                (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
                (b"rXYZ", xyz([0.4361, 0.2225, 0.0139])),
                (b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
                (b"bXYZ", xyz([0.1431, 0.0606, 0.7141])),
                (b"rTRC", trc.clone()),
                (b"gTRC", trc.clone()),
                (b"bTRC", trc),
            ],
        )
    }

    /// An `mft2` tag: identity tables, and an identity grid of 2.
    pub(crate) fn lut16() -> Vec<u8> {
        let mut d = b"mft2\0\0\0\0".to_vec();
        d.extend_from_slice(&[3, 3, 2, 0]);
        for k in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
            d.extend_from_slice(&s15(k));
        }
        d.extend_from_slice(&[0, 2, 0, 2]);
        let w = |d: &mut Vec<u8>, v: u16| d.extend_from_slice(&v.to_be_bytes());
        for _ in 0..3 {
            w(&mut d, 0);
            w(&mut d, 0xffff);
        }
        for i in 0..8u16 {
            for k in [4, 2, 1] {
                w(&mut d, if i & k != 0 { 0xffff } else { 0 });
            }
        }
        for _ in 0..3 {
            w(&mut d, 0);
            w(&mut d, 0xffff);
        }
        d
    }

    fn parse(d: &[u8]) -> Profile {
        Profile::parse(d, &Limits::default()).unwrap()
    }

    #[test]
    fn header_and_links() {
        let p = parse(&shaper(2, curv(&[0x0233])));
        assert!(p.is_matrix_shaper());
        assert_eq!((p.space, p.pcs, p.version), (RGB, XYZ, 0x0200_0000));
        let b = Budget::new(1 << 20);
        let r = p.curve(CURVES[2], &b).unwrap().unwrap();
        assert_eq!(r.table.len(), 4096);
        assert_eq!(p.xyz(WHITE).unwrap()[1], 1.0);
        assert!(p.xyz(CURVES[0]).is_none());
        assert!(p.curve(WHITE, &b).unwrap().is_none());
    }

    #[test]
    fn rejects() {
        let l = Limits::default();
        let good = shaper(4, curv(&[]));
        for n in 0..132 {
            assert!(Profile::parse(&good[..n], &l).is_err());
        }
        let mut d = good.clone();
        d[36] = 0;
        assert_eq!(
            Profile::parse(&d, &l).unwrap_err(),
            Error::Profile("header")
        );
        let mut d = good.clone();
        d[131] = 101;
        assert!(Profile::parse(&d, &l).is_err());
        let small = Limits {
            max_profile: 100,
            ..l
        };
        assert_eq!(
            Profile::parse(&good, &small).unwrap_err(),
            Error::ProfileSize
        );
        let small = Limits {
            max_alloc: 100,
            ..l
        };
        assert_eq!(
            Profile::parse(&good, &small).unwrap_err(),
            Error::AllocLimit
        );
    }

    #[test]
    fn tags_past_the_end_are_dropped() {
        let mut d = shaper(2, curv(&[]));
        d[132 + 4] = 0xff; // the offset of wtpt
        assert!(!parse(&d).has(WHITE));
        let mut d = shaper(2, curv(&[]));
        d[132 + 8..132 + 12].copy_from_slice(&[0xff; 4]);
        assert!(!parse(&d).has(WHITE));
    }

    #[test]
    fn version_is_validated() {
        let mut d = shaper(2, curv(&[]));
        d[8..12].copy_from_slice(&[0x10, 0xff, 1, 2]);
        assert_eq!(parse(&d).version, 0x0999_0000);
    }

    #[test]
    fn luts() {
        let b = Budget::new(1 << 20);
        let p = parse(&file(2, b"RGB ", b"Lab ", &[(b"A2B0", lut16())]));
        let (l, ty) = p.lut(A2B0, &b).unwrap();
        assert_eq!((l.stages.len(), ty), (3, T_LUT16));
        let mut w = [0; MAX_CHANNELS];
        w[..3].copy_from_slice(&[0, 0xffff, 0x8000]);
        assert_eq!(l.eval16(&w)[..3], [0, 0xffff, 0x8000]);
        // The same data is not a B2A tag of this profile, and not a curve.
        assert!(p.lut(B2A0, &b).is_err());
        // Every truncation is an error, never a panic.
        let d = lut16();
        for n in 0..d.len() {
            let p = parse(&file(2, b"RGB ", b"Lab ", &[(b"A2B0", d[..n].to_vec())]));
            assert!(p.lut(A2B0, &b).is_err(), "{n}");
        }
    }

    #[test]
    fn para_types() {
        let b = Budget::new(1 << 20);
        for ty in 0..6u16 {
            let mut d = b"para\0\0\0\0".to_vec();
            d.extend_from_slice(&ty.to_be_bytes());
            d.extend_from_slice(&[0, 0]);
            for _ in 0..7 {
                d.extend_from_slice(&s15(1.0));
            }
            let p = parse(&shaper(4, d));
            assert_eq!(p.curve(CURVES[0], &b).unwrap().is_some(), ty < 5);
        }
    }

    #[test]
    fn srgb() {
        let p = Profile::srgb(&Limits::default()).unwrap();
        assert!(p.is_matrix_shaper() && p.has(WHITE) && !p.has(A2B0));
        assert_eq!(p.xyz(WHITE), Some(D50));
        assert!((p.xyz(COLORANTS[0]).unwrap()[0] - 0.436).abs() < 1e-3);
    }
}
