//! Sampled functions (cmsintrp.c): 16-bit CLUTs with 1 or 3 inputs.

use crate::budget::{Budget, SMALL};
use crate::curve::linear_interp;
use crate::num::to_fixed_domain;
use crate::{Error, Result};

/// Channels of a pipeline stage: lcms2 pipelines have at most 15 (`cmsMAXCHANNELS` - 1).
pub(crate) const MAX_CHANNELS: usize = 16;

pub(crate) const CLUT_INPUTS: Error = Error::Unsupported("CLUT with other than 1 or 3 inputs");

/// A CLUT and its `cmsInterpParams`.
#[derive(Debug, Clone)]
pub(crate) struct Clut {
    /// `nodes * outputs` entries.
    pub(crate) table: Vec<u16>,
    pub(crate) inputs: usize,
    pub(crate) outputs: usize,
    /// Grid points of input 0, 1, 2 (only the first for 1 input).
    pub(crate) dims: [u32; 3],
    /// Table step of one node on input 0, 1, 2.
    pub(crate) step: [u32; 3],
}

impl Clut {
    /// The table size of a CLUT, checked: every grid has 2 to 255 points.
    pub(crate) fn size(dims: &[u32; 3], inputs: usize, outputs: usize) -> Result<usize> {
        if inputs != 1 && inputs != 3 {
            return Err(CLUT_INPUTS);
        }
        let mut n = outputs;
        for &d in &dims[..inputs] {
            if !(2..=255).contains(&d) {
                return Err(Error::Profile("CLUT grid"));
            }
            n = n.checked_mul(d as usize).ok_or(Error::AllocLimit)?;
        }
        Ok(n)
    }

    /// `cmsStageAllocCLut16bitGranular`.
    pub(crate) fn new(
        table: Vec<u16>,
        dims: [u32; 3],
        inputs: usize,
        outputs: usize,
        b: &Budget,
    ) -> Result<Self> {
        if outputs == 0
            || outputs >= MAX_CHANNELS
            || table.len() != Self::size(&dims, inputs, outputs)?
        {
            return Err(Error::Profile("CLUT size"));
        }
        b.book(SMALL)?;
        let o = outputs as u32;
        let step = if inputs == 1 {
            [o, 0, 0]
        } else {
            [o * dims[2] * dims[1], o * dims[2], o]
        };
        Ok(Self {
            table,
            inputs,
            outputs,
            dims,
            step,
        })
    }

    /// `(node offset, offset to the next node, fraction)` of the 16-bit value `v` on input `i`. At
    /// a node the step is 0: the next node has weight 0 there.
    pub(crate) fn locate(&self, i: usize, v: u16) -> (u32, u32, i32) {
        let x = to_fixed_domain((u32::from(v) * (self.dims[i] - 1)) as i32);
        let rest = x & 0xffff;
        let next = if rest == 0 { 0 } else { self.step[i] };
        ((x >> 16) as u32 * self.step[i], next, rest)
    }

    /// `Lerp16` of this table.
    pub(crate) fn eval16(&self, trilinear: bool, input: &[u16], out: &mut [u16]) {
        if self.inputs == 1 {
            let (n, d, r) = self.locate(0, input[0]);
            let t = &self.table[n as usize..];
            for (c, o) in out[..self.outputs].iter_mut().enumerate() {
                *o = linear_interp(r, i32::from(t[c]), i32::from(t[c + d as usize]));
            }
            return;
        }
        let at = [0, 1, 2].map(|i| self.locate(i, input[i]));
        let base = (at[0].0 + at[1].0 + at[2].0) as usize;
        let t = &self.table[base..];
        let step = at.map(|a| a.1 as usize);
        let rest = at.map(|a| a.2);
        let out = &mut out[..self.outputs];
        if trilinear {
            trilinear16(t, step, rest, out);
        } else {
            tetrahedral16(t, step, rest, out);
        }
    }
}

/// `TetrahedralInterp16`: `t` starts at the cell's first node.
#[inline]
pub(crate) fn tetrahedral16(t: &[u16], step: [usize; 3], rest: [i32; 3], out: &mut [u16]) {
    let [x1, y1, z1] = step;
    let [rx, ry, rz] = rest;
    // The path from the first to the last node, the axis with the largest fraction first.
    let ([s1, s2], [r1, r2, r3]) = if rx >= ry {
        if ry >= rz {
            ([x1, x1 + y1], [rx, ry, rz])
        } else if rz >= rx {
            ([z1, z1 + x1], [rz, rx, ry])
        } else {
            ([x1, x1 + z1], [rx, rz, ry])
        }
    } else if rx >= rz {
        ([y1, y1 + x1], [ry, rx, rz])
    } else if ry >= rz {
        ([y1, y1 + z1], [ry, rz, rx])
    } else {
        ([z1, z1 + y1], [rz, ry, rx])
    };
    let s3 = x1 + y1 + z1;
    for (c, o) in out.iter_mut().enumerate() {
        let [p0, p1, p2, p3] = [t[c], t[c + s1], t[c + s2], t[c + s3]].map(i32::from);
        let rest = (p1 - p0)
            .wrapping_mul(r1)
            .wrapping_add((p2 - p1).wrapping_mul(r2))
            .wrapping_add((p3 - p2).wrapping_mul(r3))
            .wrapping_add(0x8001);
        *o = p0.wrapping_add(rest.wrapping_add(rest >> 16) >> 16) as u16;
    }
}

/// `TrilinearInterp16`.
fn trilinear16(t: &[u16], step: [usize; 3], rest: [i32; 3], out: &mut [u16]) {
    let [x1, y1, z1] = step;
    let [rx, ry, rz] = rest;
    let lerp = |a: i32, l: i32, h: i32| -> i32 {
        let d = (h - l).wrapping_mul(a).wrapping_add(0x8000) >> 16;
        i32::from(l.wrapping_add(d) as u16)
    };
    for (c, o) in out.iter_mut().enumerate() {
        let d = |i: usize| i32::from(t[c + i]);
        let dx00 = lerp(rx, d(0), d(x1));
        let dx01 = lerp(rx, d(z1), d(x1 + z1));
        let dx10 = lerp(rx, d(y1), d(x1 + y1));
        let dx11 = lerp(rx, d(y1 + z1), d(x1 + y1 + z1));
        let dxy0 = lerp(ry, dx00, dx10);
        let dxy1 = lerp(ry, dx01, dx11);
        *o = lerp(rz, dxy0, dxy1) as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(grid: u32) -> Clut {
        let b = Budget::new(1 << 24);
        let mut t = Vec::new();
        for i in 0..grid * grid * grid {
            for d in [grid * grid, grid, 1] {
                t.push(crate::num::quantize_val(i / d % grid, grid));
            }
        }
        Clut::new(t, [grid; 3], 3, 3, &b).unwrap()
    }

    #[test]
    fn identity_grid_2() {
        let c = identity(2);
        let mut out = [0; 3];
        for v in [
            [0, 0, 0],
            [0xffff; 3],
            [0xffff, 0, 1],
            [1, 2, 3],
            [0x8000, 0x1234, 0xfffe],
        ] {
            for tri in [false, true] {
                c.eval16(tri, &v, &mut out);
                for (a, b) in v.iter().zip(out) {
                    assert!((i32::from(*a) - i32::from(b)).abs() <= 1, "{v:?} {out:?}");
                }
            }
        }
    }

    #[test]
    fn nodes_are_exact_and_in_bounds() {
        for grid in [2, 3, 17, 33, 49] {
            let c = identity(grid);
            let mut out = [0; 3];
            for k in 0..grid {
                let v = crate::num::quantize_val(k, grid);
                for p in [[v, v, v], [v, 0, 0xffff], [0xffff, v, 0], [0, 0xffff, v]] {
                    for tri in [false, true] {
                        c.eval16(tri, &p, &mut out);
                        for (a, b) in p.iter().zip(out) {
                            assert!((i32::from(*a) - i32::from(b)).abs() <= 1);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(Clut::size(&[2, 3, 4], 3, 3), Ok(72));
        assert!(Clut::size(&[0, 3, 4], 3, 3).is_err());
        assert!(Clut::size(&[2, 2, 2], 4, 3).is_err());
        let b = Budget::new(1000);
        let g = Clut::new(vec![0, 10, 0xffff, 20], [2, 0, 0], 1, 2, &b).unwrap();
        let mut o = [0; 2];
        g.eval16(false, &[0xffff], &mut o);
        assert_eq!(o, [0xffff, 20]);
        g.eval16(false, &[0x8000], &mut o);
        assert_eq!(o, [0x8000, 15]);
    }
}
