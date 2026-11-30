//! The memory of one call: every allocation is booked before it is made.

use crate::{Error, Result};
use std::cell::Cell;

/// Booked per small object (a stage, a boxed table header) that is not booked byte by byte.
pub(crate) const SMALL: usize = 256;

/// What one call may still allocate. Bookings are not given back, so the sum of all allocations
/// of the call stays under `max_alloc`.
pub(crate) struct Budget(Cell<usize>);

impl Budget {
    pub(crate) fn new(max: usize) -> Self {
        Self(Cell::new(max))
    }

    pub(crate) fn book(&self, n: usize) -> Result<()> {
        let left = self.0.get().checked_sub(n).ok_or(Error::AllocLimit)?;
        self.0.set(left);
        Ok(())
    }

    /// An empty vector with room for exactly `n` items, booked.
    pub(crate) fn vec<T>(&self, n: usize) -> Result<Vec<T>> {
        let bytes = n.checked_mul(size_of::<T>()).ok_or(Error::AllocLimit)?;
        self.book(bytes)?;
        let mut v = Vec::new();
        v.try_reserve_exact(n).map_err(|_| Error::OutOfMemory)?;
        Ok(v)
    }

    /// `n` zeroed items, booked.
    pub(crate) fn zeroed<T: Copy + Default>(&self, n: usize) -> Result<Vec<T>> {
        let mut v = self.vec(n)?;
        v.resize(n, T::default());
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books() {
        let b = Budget::new(100);
        assert_eq!(b.zeroed::<u16>(50).unwrap().len(), 50);
        assert_eq!(b.book(1), Err(Error::AllocLimit));
        assert_eq!(
            Budget::new(usize::MAX).zeroed::<u64>(usize::MAX / 4),
            Err(Error::AllocLimit)
        );
    }
}
