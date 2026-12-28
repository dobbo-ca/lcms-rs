//! Tone curves (cmsgamma.c). Only what the ICC types `curv` and `para` can make: a table, or one
//! parametric segment of type 1 to 5 (or its inverse) over the whole line.

use crate::Result;
use crate::budget::{Budget, SMALL};
use crate::matrix::DET_TOLERANCE;
use crate::num::{quantize_val, saturate_word, to_fixed_domain};
use crate::pow::pow;
use std::sync::Arc;

const MINUS_INF: f64 = -1E22f32 as f64;
const PLUS_INF: f64 = 1E22f32 as f64;

/// Points of a table built from a parametric curve.
const GRID: u32 = 4096;

#[derive(Debug)]
pub(crate) struct Curve {
    /// Never empty.
    pub(crate) table: Vec<u16>,
    seg: Option<Segment>,
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    kind: i32,
    p: [f64; 7],
    /// The break point of type -4, which does not depend on the argument.
    disc: f64,
}

impl Segment {
    fn new(kind: i32, p: [f64; 7]) -> Self {
        let e = p[1] * p[4] + p[2];
        let disc = if kind != -4 || e < 0.0 {
            0.0
        } else {
            pow(e, p[0])
        };
        Self { kind, p, disc }
    }
}

impl Curve {
    /// `cmsBuildTabulatedToneCurve16`. An empty table is not a curve (`None`).
    pub(crate) fn table(table: Vec<u16>, b: &Budget) -> Result<Option<Arc<Self>>> {
        if table.is_empty() {
            return Ok(None);
        }
        b.book(SMALL)?;
        Ok(Some(Arc::new(Self { table, seg: None })))
    }

    /// `cmsBuildParametricToneCurve`.
    pub(crate) fn parametric(kind: i32, p: [f64; 7], b: &Budget) -> Result<Arc<Self>> {
        let n = if kind == 1 && (p[0] - 1.0).abs() < 0.001 {
            2
        } else {
            GRID
        };
        let mut c = Self {
            table: b.vec(n as usize)?,
            seg: Some(Segment::new(kind, p)),
        };
        for i in 0..n {
            let r = f64::from(i) / f64::from(n - 1);
            let v = saturate_word(c.eval_segment(r) * 65535.0);
            c.table.push(v);
        }
        b.book(SMALL)?;
        Ok(Arc::new(c))
    }

    /// `EvalSegmentedFn`.
    #[inline]
    fn eval_segment(&self, r: f64) -> f64 {
        let Some(s) = &self.seg else {
            return MINUS_INF;
        };
        if r > MINUS_INF && r <= PLUS_INF {
            let v = eval_parametric(s, r);
            // C asks `isinf` first, which is true for both signs: its branch for -infinity is dead.
            return if v.is_infinite() { PLUS_INF } else { v };
        }
        MINUS_INF
    }

    /// `cmsEvalToneCurveFloat`.
    #[inline]
    pub(crate) fn eval_float(&self, v: f32) -> f32 {
        if self.seg.is_none() {
            let o = self.eval16(saturate_word(f64::from(v) * 65535.0));
            return (f64::from(o) / 65535.0) as f32;
        }
        self.eval_segment(f64::from(v)) as f32
    }

    /// `cmsEvalToneCurve16` (`LinLerp1D`).
    pub(crate) fn eval16(&self, v: u16) -> u16 {
        lerp_1d(&self.table, v)
    }

    /// `cmsIsToneCurveLinear`.
    pub(crate) fn is_linear(&self) -> bool {
        let n = self.table.len() as u32;
        self.table
            .iter()
            .zip(0..)
            .all(|(&t, i)| (i32::from(t) - i32::from(quantize_val(i, n))).abs() <= 0x0f)
    }

    /// `cmsIsToneCurveDescending`.
    pub(crate) fn is_descending(&self) -> bool {
        match (self.table.first(), self.table.last()) {
            (Some(a), Some(b)) => a > b,
            _ => false,
        }
    }

    /// `cmsIsToneCurveMonotonic`, with its ripple of 2.
    pub(crate) fn is_monotonic(&self) -> bool {
        let up = |w: &[u16]| i32::from(w[0]) - i32::from(w[1]) <= 2;
        let down = |w: &[u16]| i32::from(w[1]) - i32::from(w[0]) <= 2;
        if self.is_descending() {
            self.table.windows(2).all(down)
        } else {
            self.table.windows(2).all(up)
        }
    }

    /// `IsDegenerated` of cmsopt.c.
    pub(crate) fn is_degenerated(&self) -> bool {
        let n = self.table.len();
        let zeros = self.table.iter().filter(|&&v| v == 0).count();
        let poles = self.table.iter().filter(|&&v| v == 0xffff).count();
        if zeros == 1 && poles == 1 {
            return false;
        }
        zeros > n / 20 || poles > n / 20
    }

    /// `cmsReverseToneCurveEx` with 4096 samples, the only count in use.
    pub(crate) fn reverse(&self, b: &Budget) -> Result<Arc<Self>> {
        if let Some(s) = &self.seg
            && s.kind > 0
        {
            return Self::parametric(-s.kind, s.p, b);
        }
        let mut out = b.vec(GRID as usize)?;
        let ascending = !self.is_descending();
        let (mut slope, mut icept) = (0.0, 0.0);
        let last = (self.table.len() as u32).wrapping_sub(1);
        for (i, cell) in (0..GRID).zip(self.intervals()) {
            let y = f64::from(i) * 65535.0 / f64::from(GRID - 1);
            if let Some(j) = (cell as usize).checked_sub(1) {
                let x1 = f64::from(self.table[j]);
                let x2 = f64::from(self.table[j + 1]);
                let y1 = (j as f64 * 65535.0) / f64::from(last);
                let y2 = ((j + 1) as f64 * 65535.0) / f64::from(last);
                if x1 == x2 {
                    out.push(saturate_word(if ascending { y2 } else { y1 }));
                    continue;
                }
                slope = (y2 - y1) / (x2 - x1);
                icept = y2 - slope * x2;
            }
            out.push(saturate_word(slope * y + icept));
        }
        b.book(SMALL)?;
        Ok(Arc::new(Self {
            table: out,
            seg: None,
        }))
    }

    /// `GetInterval` for every sample of `reverse` at once: 1 + the cell that holds the value
    /// `i * 65535 / (GRID - 1)`, or 0. An ascending table takes the last such cell, any other the
    /// first. A cell marks its own samples, so a monotonic table costs one pass, not one per sample.
    fn intervals(&self) -> [u32; GRID as usize] {
        let t = &self.table;
        let mut cells = [0; GRID as usize];
        let mut mark = |(j, w): (usize, &[u16])| {
            let (lo, hi) = (u32::from(w[0].min(w[1])), u32::from(w[0].max(w[1])));
            // The first sample at or above `lo`, and the one after the last at or below `hi`.
            let from = (lo * (GRID - 1)).div_ceil(65535) as usize;
            let to = (hi * (GRID - 1) / 65535) as usize + 1;
            cells[from..to].fill(j as u32 + 1);
        };
        // The cell marked last wins.
        if t.first() < t.last() {
            t.windows(2).enumerate().for_each(&mut mark);
        } else {
            t.windows(2).enumerate().rev().for_each(&mut mark);
        }
        cells
    }
}

/// `LinearInterp`.
pub(crate) fn linear_interp(a: i32, l: i32, h: i32) -> u16 {
    let d = (h.wrapping_sub(l) as u32)
        .wrapping_mul(a as u32)
        .wrapping_add(0x8000);
    (d >> 16).wrapping_add(l as u32) as u16
}

/// `LinLerp1D`. A table of one entry gives that entry (C reads one entry past the end there, and
/// its weight is 0).
#[inline]
pub(crate) fn lerp_1d(t: &[u16], v: u16) -> u16 {
    let domain = t.len().saturating_sub(1);
    if v == 0xffff {
        return t.get(domain).copied().unwrap_or(0);
    }
    let x = to_fixed_domain((domain as u32).wrapping_mul(u32::from(v)) as i32);
    let cell = (x >> 16) as usize;
    let y0 = t.get(cell).copied().unwrap_or(0);
    let y1 = t.get(cell.wrapping_add(1)).copied().unwrap_or(y0);
    linear_interp(x & 0xffff, i32::from(y0), i32::from(y1))
}

/// `DefaultEvalParametricFn`, types 1 to 5 and their inverses.
fn eval_parametric(s: &Segment, r: f64) -> f64 {
    let p = &s.p;
    let zero = |v: f64| v.abs() < DET_TOLERANCE;
    match s.kind {
        1 => {
            if r < 0.0 {
                if zero(p[0] - 1.0) { r } else { 0.0 }
            } else {
                pow(r, p[0])
            }
        }
        -1 => {
            if r < 0.0 {
                if zero(p[0] - 1.0) { r } else { 0.0 }
            } else if zero(p[0]) {
                PLUS_INF
            } else {
                pow(r, 1.0 / p[0])
            }
        }
        2 => {
            if zero(p[1]) {
                return 0.0;
            }
            let disc = -p[2] / p[1];
            if r >= disc {
                let e = p[1] * r + p[2];
                if e > 0.0 { pow(e, p[0]) } else { 0.0 }
            } else {
                0.0
            }
        }
        -2 => {
            if zero(p[0]) || zero(p[1]) {
                return 0.0;
            }
            let v = if r < 0.0 {
                0.0
            } else {
                (pow(r, 1.0 / p[0]) - p[2]) / p[1]
            };
            if v < 0.0 { 0.0 } else { v }
        }
        3 => {
            if zero(p[1]) {
                return 0.0;
            }
            let disc = -p[2] / p[1];
            let disc = if disc < 0.0 { 0.0 } else { disc };
            if r >= disc {
                let e = p[1] * r + p[2];
                if e > 0.0 { pow(e, p[0]) + p[3] } else { 0.0 }
            } else {
                p[3]
            }
        }
        -3 => {
            if zero(p[1]) {
                return 0.0;
            }
            if r >= p[3] {
                let e = r - p[3];
                if e > 0.0 {
                    (pow(e, 1.0 / p[0]) - p[2]) / p[1]
                } else {
                    0.0
                }
            } else {
                -p[2] / p[1]
            }
        }
        4 => {
            if r >= p[4] {
                let e = p[1] * r + p[2];
                if e > 0.0 { pow(e, p[0]) } else { 0.0 }
            } else {
                r * p[3]
            }
        }
        -4 => {
            if zero(p[0]) || zero(p[1]) || zero(p[3]) {
                return 0.0;
            }
            if r >= s.disc {
                (pow(r, 1.0 / p[0]) - p[2]) / p[1]
            } else {
                r / p[3]
            }
        }
        5 => {
            if r >= p[4] {
                let e = p[1] * r + p[2];
                if e > 0.0 { pow(e, p[0]) + p[5] } else { p[5] }
            } else {
                r * p[3] + p[6]
            }
        }
        -5 => {
            if zero(p[1]) || zero(p[3]) {
                return 0.0;
            }
            let disc = p[3] * p[4] + p[6];
            if r >= disc {
                let e = r - p[5];
                if e < 0.0 {
                    0.0
                } else {
                    (pow(e, 1.0 / p[0]) - p[2]) / p[1]
                }
            } else {
                (r - p[6]) / p[3]
            }
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b() -> Budget {
        Budget::new(1 << 24)
    }

    #[test]
    fn gamma_one_has_two_entries() {
        let c = Curve::parametric(1, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], &b()).unwrap();
        assert_eq!(c.table, [0, 0xffff]);
        assert!(c.is_linear() && c.is_monotonic());
        assert_eq!(c.eval16(0x1234), 0x1234);
        assert_eq!(c.eval_float(0.5), 0.5);
        assert_eq!(c.eval_float(-0.5), -0.5);
    }

    #[test]
    fn tables() {
        let c = Curve::table(vec![7], &b()).unwrap().unwrap();
        assert_eq!((c.eval16(0), c.eval16(40000), c.eval16(0xffff)), (7, 7, 7));
        assert!(Curve::table(vec![], &b()).unwrap().is_none());
        let c = Curve::table(vec![0, 0x8000, 0xffff], &b())
            .unwrap()
            .unwrap();
        assert_eq!(c.eval16(0x8000), 0x8000);
        let r = c.reverse(&b()).unwrap();
        assert_eq!(r.table.len(), 4096);
        assert_eq!((r.table[0], r.table[4095]), (0, 0xffff));
        let d = Curve::table(vec![0xffff, 0], &b()).unwrap().unwrap();
        assert!(d.is_descending() && d.is_monotonic() && !d.is_linear());
    }

    /// `intervals` against the search of `GetInterval`, sample by sample.
    #[test]
    fn intervals_equal_the_search() {
        let mut s = 88_172_645_463_325_252u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for n in [1, 2, 3, 17, 256, 4096, 5000] {
            for shape in 0..4 {
                let table: Vec<u16> = (0..n)
                    .map(|i| {
                        let ramp = (i * 65535 / n.max(2)) as u16;
                        match shape {
                            0 => next() as u16,
                            1 => ramp.saturating_add((next() % 64) as u16),
                            2 => 0xffff - ramp,
                            _ => [0, 7, 0x8000, 0xffff][next() as usize % 4],
                        }
                    })
                    .collect();
                let c = Curve::table(table, &b()).unwrap().unwrap();
                let t = &c.table;
                for (i, got) in c.intervals().into_iter().enumerate() {
                    let v = i as f64 * 65535.0 / f64::from(GRID - 1);
                    let holds = |w: &[u16]| {
                        v >= f64::from(w[0].min(w[1])) && v <= f64::from(w[0].max(w[1]))
                    };
                    let want = if t.first() < t.last() {
                        t.windows(2).rposition(holds)
                    } else {
                        t.windows(2).position(holds)
                    };
                    assert_eq!(got as usize, want.map_or(0, |j| j + 1), "{n} {shape} {i}");
                }
            }
        }
    }

    /// lcms2 maps both infinities to +1E22.
    #[test]
    fn minus_infinity_is_plus_infinity() {
        let p = [-1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0];
        let c = Curve::parametric(4, p, &b())
            .unwrap()
            .reverse(&b())
            .unwrap();
        assert_eq!(c.eval_float(0.0), 1e22);
        assert_eq!(c.table[0], 0xffff);
    }

    #[test]
    fn inverses_of_parametric_curves() {
        let p = [
            2.4,
            1.0 / 1.055,
            0.055 / 1.055,
            1.0 / 12.92,
            0.04045,
            0.01,
            0.02,
        ];
        for kind in 1..=5 {
            let c = Curve::parametric(kind, p, &b()).unwrap();
            let i = c.reverse(&b()).unwrap();
            for k in 3..=10 {
                let x = k as f32 / 10.0;
                assert!(
                    (i.eval_float(c.eval_float(x)) - x).abs() < 1e-4,
                    "{kind} {x}"
                );
            }
        }
    }
}
