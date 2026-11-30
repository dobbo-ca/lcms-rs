//! ICC profile to sRGB transforms, bit-exact with the core of Little CMS 2.12.
//!
//! Under construction: see the README for what works.
//!
//! # Resource limits
//!
//! Every call that allocates takes a [`Limits`]. `max_alloc` bounds the bytes one call may
//! allocate, and `max_profile` the size of one profile. No thread is spawned.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod error;
mod limits;

pub use error::Error;
pub use limits::Limits;

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
