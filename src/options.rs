//! Intents, flags and pixel formats.

use crate::{Error, Result};
use std::ops::BitOr;

/// The rendering intent, with the ICC numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Intent {
    /// `INTENT_PERCEPTUAL`.
    #[default]
    Perceptual = 0,
    /// `INTENT_RELATIVE_COLORIMETRIC`.
    RelativeColorimetric = 1,
    /// `INTENT_SATURATION`.
    Saturation = 2,
    /// `INTENT_ABSOLUTE_COLORIMETRIC`.
    AbsoluteColorimetric = 3,
}

impl Intent {
    /// The four intents.
    pub const ALL: [Self; 4] = [
        Self::Perceptual,
        Self::RelativeColorimetric,
        Self::Saturation,
        Self::AbsoluteColorimetric,
    ];
}

/// The `cmsFLAGS_` of a transform, with the lcms2 values. Combine them with `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags(u32);

impl Flags {
    /// No flag: the lcms2 default.
    pub const NONE: Self = Self(0);
    /// Keep the curves after a resampled CLUT.
    pub const CLUT_POST_LINEARIZATION: Self = Self(0x0001);
    /// Keep the curves before a resampled CLUT.
    pub const CLUT_PRE_LINEARIZATION: Self = Self(0x0010);
    /// No one-pixel cache. The output is the same; this crate has no such cache.
    pub const NOCACHE: Self = Self(0x0040);
    /// No optimisation: each pixel goes through the whole float pipeline.
    pub const NOOPTIMIZE: Self = Self(0x0100);
    /// Resample on a grid of 49 points.
    pub const HIGHRESPRECALC: Self = Self(0x0400);
    /// Resample on a grid of 17 points.
    pub const LOWRESPRECALC: Self = Self(0x0800);
    /// Black point compensation. lcms2 does it without the flag for the perceptual and saturation
    /// intents when the output profile is v4, as the built-in sRGB profile is.
    pub const BLACKPOINTCOMPENSATION: Self = Self(0x2000);

    const ALL: u32 = 0x0001 | 0x0010 | 0x0040 | 0x0100 | 0x0400 | 0x0800 | 0x2000;

    /// The flags with these lcms2 bits.
    ///
    /// # Errors
    ///
    /// [`Error::Unsupported`] for a bit that is not one of the constants.
    pub fn from_bits(bits: u32) -> Result<Self> {
        if bits & !Self::ALL != 0 {
            return Err(Error::Unsupported("flag"));
        }
        Ok(Self(bits))
    }

    /// The lcms2 bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Are all flags of `other` set?
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Flags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// How a transform is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransformOptions {
    /// The rendering intent.
    pub intent: Intent,
    /// The flags.
    pub flags: Flags,
}

/// The layout of a pixel, the same for input and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// `TYPE_RGB_8`.
    Rgb8,
    /// `TYPE_BGR_8`.
    Bgr8,
    /// `TYPE_RGBA_8`. The alpha byte does not change.
    Rgba8,
    /// `TYPE_ARGB_8`. The alpha byte does not change.
    Argb8,
}

impl PixelFormat {
    /// Bytes per pixel.
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::Rgb8 | Self::Bgr8 => 3,
            Self::Rgba8 | Self::Argb8 => 4,
        }
    }

    /// The places of red, green and blue.
    pub(crate) const fn places(self) -> [usize; 3] {
        match self {
            Self::Rgb8 | Self::Rgba8 => [0, 1, 2],
            Self::Bgr8 => [2, 1, 0],
            Self::Argb8 => [1, 2, 3],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        let f = Flags::HIGHRESPRECALC | Flags::NOCACHE;
        assert_eq!(f.bits(), 0x440);
        assert!(f.contains(Flags::NOCACHE) && !f.contains(Flags::NOOPTIMIZE));
        assert_eq!(Flags::from_bits(0x440), Ok(f));
        for bit in [
            0x2,
            0x4,
            0x8,
            0x20,
            0x80,
            0x200,
            0x1000,
            0x4000,
            0x0800_0000,
        ] {
            assert_eq!(Flags::from_bits(bit), Err(Error::Unsupported("flag")));
        }
    }
}
