//! Caps on one call.

/// Caps on one call. The defaults are finite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes one call may allocate, as the sum of all its allocations (default 256 MiB). More is
    /// [`Error::AllocLimit`](crate::Error::AllocLimit).
    pub max_alloc: usize,
    /// Bytes of one profile (default 64 MiB). More is
    /// [`Error::ProfileSize`](crate::Error::ProfileSize).
    pub max_profile: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_alloc: 256 << 20,
            max_profile: 64 << 20,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_finite() {
        let l = Limits::default();
        assert_eq!((l.max_alloc, l.max_profile), (256 << 20, 64 << 20));
    }
}
