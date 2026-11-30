//! A big-endian reader with the semantics of lcms2's memory IO handler: a read past the end fails
//! and does not move, a seek to the end is allowed.

use crate::num::s15f16;

/// `None` means that lcms2's read fails.
pub(crate) struct Io<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Io<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn tell(&self) -> usize {
        self.pos
    }

    pub(crate) fn seek(&mut self, at: u32) -> Option<()> {
        let at = at as usize;
        if at > self.data.len() {
            return None;
        }
        self.pos = at;
        Some(())
    }

    pub(crate) fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.data.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[v]| v)
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub(crate) fn s15f16(&mut self) -> Option<f64> {
        self.u32().map(s15f16)
    }

    pub(crate) fn s15f16s<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut v = [0.0; N];
        for o in &mut v {
            *o = self.s15f16()?;
        }
        Some(v)
    }

    /// `_cmsReadTypeBase`: the type signature, and 4 reserved bytes.
    pub(crate) fn type_base(&mut self) -> Option<u32> {
        self.array::<8>()
            .map(|[a, b, c, d, ..]| u32::from_be_bytes([a, b, c, d]))
    }

    /// `_cmsReadAlignment`.
    pub(crate) fn align(&mut self) -> Option<()> {
        self.bytes(self.pos.wrapping_neg() & 3).map(|_| ())
    }
}
