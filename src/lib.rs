//! ICC profile to sRGB transforms, bit-exact with the core of Little CMS 2.12.
//!
//! [`Profile::parse`] reads an ICC profile, [`Transform::to_srgb`] makes a transform to the
//! built-in sRGB profile, and [`Transform::apply_rgb8`] converts a row of pixels in place. For the
//! same intent and [`Flags`], the bytes equal those of `cmsDoTransform`.
//!
//! ```
//! use lcms::{Flags, Intent, Limits, Profile, Transform, TransformOptions};
//!
//! # fn main() -> lcms::Result<()> {
//! // At most 16 MiB for each call.
//! let limits = Limits { max_alloc: 16 << 20, ..Limits::default() };
//! # let icc = Profile::srgb(&limits)?;
//! # let _ = |bytes: &[u8]| -> lcms::Result<Profile> {
//! let icc = Profile::parse(bytes, &limits)?;
//! # Ok(icc) };
//! let options = TransformOptions {
//!     intent: Intent::Perceptual,
//!     flags: Flags::HIGHRESPRECALC,
//! };
//! let transform = Transform::to_srgb_with(&icc, &options, &limits)?;
//! let mut row = [255, 0, 0, 0, 255, 0];
//! transform.apply_rgb8(&mut row)?;
//! # Ok(()) }
//! ```
//!
//! # Resource limits
//!
//! Every call that allocates takes a [`Limits`]. `max_alloc` bounds the bytes one call may
//! allocate ([`Error::AllocLimit`]), and `max_profile` the size of one profile
//! ([`Error::ProfileSize`]). The `apply` calls allocate nothing. No thread is spawned; a
//! [`Transform`] can be shared by any number of threads.
#![deny(
    unsafe_code,
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks
)]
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

mod blackpoint;
mod budget;
mod curve;
mod error;
mod interp;
mod io;
mod limits;
mod link;
mod matrix;
mod num;
mod opt;
mod options;
mod pipeline;
mod pow;
mod profile;
mod simd;
mod transform;

pub use error::Error;
pub use limits::Limits;
pub use options::{Flags, Intent, PixelFormat, TransformOptions};
pub use profile::Profile;
pub use transform::Transform;

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
