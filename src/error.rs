//! The one error enum.

use std::fmt;

/// Why a call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A profile, or the pair of profiles, that lcms2 rejects too.
    Profile(&'static str),
    /// A feature that lcms2 has and this crate does not.
    Unsupported(&'static str),
    /// The profile is larger than `Limits::max_profile`.
    ProfileSize,
    /// The call would allocate more than `Limits::max_alloc`.
    AllocLimit,
    /// The allocator refused a size that is within the limits.
    OutOfMemory,
    /// A pixel buffer has the wrong length.
    BufferLength,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile(s) => write!(f, "lcms: bad profile: {s}"),
            Self::Unsupported(s) => write!(f, "lcms: unsupported: {s}"),
            Self::ProfileSize => f.write_str("lcms: profile over the size limit"),
            Self::AllocLimit => f.write_str("lcms: memory limit exceeded"),
            Self::OutOfMemory => f.write_str("lcms: out of memory"),
            Self::BufferLength => f.write_str("lcms: wrong pixel buffer length"),
        }
    }
}

impl std::error::Error for Error {}
