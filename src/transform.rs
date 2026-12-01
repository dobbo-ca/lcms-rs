//! Transforms (cmsxform.c).

use crate::budget::{Budget, SMALL};
use crate::link::{Link, link};
use crate::num::from_16_to_8;
use crate::opt::{Eval, optimize};
use crate::profile::{CLASS_ABSTRACT, CLASS_LINK, CLASS_NAMED, LAB, Profile, RGB, XYZ};
use crate::simd::{self, Tier};
use crate::{Error, Flags, Intent, Limits, PixelFormat, Result, TransformOptions};

/// A transform from one RGB profile to another. It does not change after it is made, so one
/// transform serves all threads.
#[derive(Debug)]
pub struct Transform {
    eval: Eval,
    tier: Tier,
}

impl Transform {
    /// A transform to the built-in sRGB profile, with no flags.
    ///
    /// # Errors
    ///
    /// As [`Transform::new`].
    pub fn to_srgb(src: &Profile, intent: Intent, limits: &Limits) -> Result<Self> {
        let options = TransformOptions {
            intent,
            flags: Flags::NONE,
        };
        Self::to_srgb_with(src, &options, limits)
    }

    /// A transform to the built-in sRGB profile.
    ///
    /// # Errors
    ///
    /// As [`Transform::new`].
    pub fn to_srgb_with(
        src: &Profile,
        options: &TransformOptions,
        limits: &Limits,
    ) -> Result<Self> {
        let b = Budget::new(limits.max_alloc);
        Self::make(src, &Profile::srgb_in(&b)?, options, &b)
    }

    /// `cmsCreateTransform(src, RGB_8, dst, RGB_8, options.intent, options.flags)`.
    ///
    /// # Errors
    ///
    /// [`Error::Profile`] if lcms2 makes no transform, [`Error::Unsupported`] for the features out
    /// of scope, [`Error::AllocLimit`] if it needs more than `limits.max_alloc`.
    pub fn new(
        src: &Profile,
        dst: &Profile,
        options: &TransformOptions,
        limits: &Limits,
    ) -> Result<Self> {
        Self::make(src, dst, options, &Budget::new(limits.max_alloc))
    }

    fn make(src: &Profile, dst: &Profile, options: &TransformOptions, b: &Budget) -> Result<Self> {
        for p in [src, dst] {
            if matches!(p.class, CLASS_LINK | CLASS_ABSTRACT | CLASS_NAMED) {
                return Err(Error::Unsupported("profile class"));
            }
        }
        // GetXFormColorSpaces and IsProperColorSpace: RGB at both ends.
        let exit = if src.pcs == XYZ || src.pcs == LAB {
            dst.space
        } else {
            dst.pcs
        };
        if src.space != RGB || exit != RGB {
            return Err(Error::Profile("not an RGB profile"));
        }
        let TransformOptions { intent, flags } = *options;
        let bpc = flags.contains(Flags::BLACKPOINTCOMPENSATION);
        let chain = [(Link::Icc(src), intent), (Link::Icc(dst), intent)];
        let lut = link(&chain, bpc, b)?;
        if lut.inputs != 3 || lut.outputs != 3 {
            return Err(Error::Profile("channel count"));
        }
        // The first call reads an environment variable.
        b.book(SMALL)?;
        Ok(Self {
            eval: optimize(lut, intent, flags, b)?,
            tier: simd::tier(),
        })
    }

    /// Turns the SIMD kernels off, for the fuzz target that compares them with the scalar code.
    #[cfg(fuzzing)]
    #[doc(hidden)]
    pub fn without_simd(&mut self) {
        self.tier = Tier::Scalar;
    }

    /// Converts a row of `TYPE_RGB_8` pixels in place.
    ///
    /// # Errors
    ///
    /// [`Error::BufferLength`] if the length is not a multiple of 3; the row is unchanged then.
    pub fn apply_rgb8(&self, row: &mut [u8]) -> Result<()> {
        self.apply(PixelFormat::Rgb8, row)
    }

    /// Converts a row of pixels in place. Allocates nothing.
    ///
    /// # Errors
    ///
    /// [`Error::BufferLength`] if the length is not a multiple of the pixel size; the row is
    /// unchanged then.
    pub fn apply(&self, format: PixelFormat, row: &mut [u8]) -> Result<()> {
        if !row.len().is_multiple_of(format.bytes()) {
            return Err(Error::BufferLength);
        }
        let places = format.places();
        if format.bytes() == 3 {
            self.run::<3>(places, row);
        } else {
            self.run::<4>(places, row);
        }
        Ok(())
    }

    /// Converts an image in place: `height` rows of `width` pixels, each row `stride` bytes after
    /// the one before. The bytes between the rows do not change.
    ///
    /// # Errors
    ///
    /// [`Error::BufferLength`] if a row is longer than `stride`, or if `data` is too short for the
    /// last row; `data` is unchanged then.
    pub fn apply_image(
        &self,
        format: PixelFormat,
        data: &mut [u8],
        width: usize,
        height: usize,
        stride: usize,
    ) -> Result<()> {
        let row = width
            .checked_mul(format.bytes())
            .filter(|&r| r <= stride)
            .ok_or(Error::BufferLength)?;
        if row == 0 || height == 0 {
            return Ok(());
        }
        let fits = stride
            .checked_mul(height - 1)
            .and_then(|n| n.checked_add(row))
            .is_some_and(|n| n <= data.len());
        if !fits {
            return Err(Error::BufferLength);
        }
        for r in data.chunks_mut(stride).take(height) {
            self.apply(format, &mut r[..row])?;
        }
        Ok(())
    }

    fn run<const N: usize>(&self, places: [usize; 3], row: &mut [u8]) {
        match &self.eval {
            Eval::Identity => {}
            Eval::Shaper(s) => {
                if !simd::shaper::<N>(self.tier, s, places, row) {
                    each::<N>(places, row, s.pixel());
                }
            }
            Eval::Clut(c) => {
                if c.has_post() || !simd::clut::<N>(self.tier, c, places, row) {
                    each::<N>(places, row, |p| c.words(p).map(from_16_to_8));
                }
            }
            e => each::<N>(places, row, |p| e.pixel(p)),
        }
    }
}

/// Calls `f` on every pixel.
#[inline]
fn each<const N: usize>([r, g, b]: [usize; 3], row: &mut [u8], f: impl Fn([u8; 3]) -> [u8; 3]) {
    for p in row.as_chunks_mut::<N>().0 {
        [p[r], p[g], p[b]] = f([p[r], p[g], p[b]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::tests::{curv, file, lut16, shaper, xyz};

    fn parse(d: &[u8]) -> Profile {
        Profile::parse(d, &Limits::default()).unwrap()
    }

    fn options(intent: Intent, flags: Flags) -> TransformOptions {
        TransformOptions { intent, flags }
    }

    #[test]
    fn transform_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Transform>();
        check::<Profile>();
    }

    #[test]
    fn srgb_to_srgb_is_the_identity() {
        let l = Limits::default();
        let s = Profile::srgb(&l).unwrap();
        for i in Intent::ALL {
            let t = Transform::to_srgb(&s, i, &l).unwrap();
            let mut row: Vec<u8> = (0..=255).flat_map(|v| [v, 255 - v, v / 2]).collect();
            let want = row.clone();
            t.apply_rgb8(&mut row).unwrap();
            assert_eq!(row, want);
        }
    }

    #[test]
    fn all_paths_agree_roughly() {
        let l = Limits::default();
        let shaper = parse(&shaper(2, curv(&[0x0233])));
        let lut = parse(&file(
            2,
            b"RGB ",
            b"Lab ",
            &[
                (b"A2B0", lut16()),
                (b"B2A0", lut16()),
                (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
            ],
        ));
        let srgb = Profile::srgb(&l).unwrap();
        for (p, d) in [(&shaper, &shaper), (&lut, &lut), (&shaper, &srgb)] {
            for intent in Intent::ALL {
                let exact = Transform::new(p, d, &options(intent, Flags::NOOPTIMIZE), &l).unwrap();
                for flags in [
                    Flags::NONE,
                    Flags::HIGHRESPRECALC,
                    Flags::CLUT_PRE_LINEARIZATION | Flags::CLUT_POST_LINEARIZATION,
                ] {
                    let t = Transform::new(p, d, &options(intent, flags), &l).unwrap();
                    // Neutral colours stay inside every gamut here.
                    for v in [0u8, 64, 128, 200, 255] {
                        let (mut a, mut b) = ([v; 3], [v; 3]);
                        t.apply_rgb8(&mut a).unwrap();
                        exact.apply_rgb8(&mut b).unwrap();
                        for (a, b) in a.iter().zip(b) {
                            assert!(
                                (i32::from(*a) - i32::from(b)).abs() <= 8,
                                "{intent:?} {flags:?} {v}: {a} {b}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn formats_and_strides() {
        let l = Limits::default();
        let p = parse(&shaper(4, curv(&[0x0180])));
        let t = Transform::to_srgb(&p, Intent::Perceptual, &l).unwrap();
        let mut rgb = [10, 100, 200];
        t.apply_rgb8(&mut rgb).unwrap();
        assert_ne!(rgb, [10, 100, 200]);
        let [r, g, b] = rgb;
        let mut v = [200, 100, 10];
        t.apply(PixelFormat::Bgr8, &mut v).unwrap();
        assert_eq!(v, [b, g, r]);
        let mut v = [10, 100, 200, 77];
        t.apply(PixelFormat::Rgba8, &mut v).unwrap();
        assert_eq!(v, [r, g, b, 77]);
        let mut v = [77, 10, 100, 200];
        t.apply(PixelFormat::Argb8, &mut v).unwrap();
        assert_eq!(v, [77, r, g, b]);
        assert_eq!(t.apply_rgb8(&mut [0; 4]), Err(Error::BufferLength));
        assert_eq!(
            t.apply(PixelFormat::Rgba8, &mut [0; 6]),
            Err(Error::BufferLength)
        );

        // 2 x 2 with a stride of 8: the two bytes after each row stay.
        let mut img = [
            10, 100, 200, 10, 100, 200, 1, 2, 10, 100, 200, 10, 100, 200, 3,
        ];
        t.apply_image(PixelFormat::Rgb8, &mut img, 2, 2, 8).unwrap();
        assert_eq!(img, [r, g, b, r, g, b, 1, 2, r, g, b, r, g, b, 3]);
        let mut short = [0; 13];
        for (w, h, s) in [
            (2, 2, 8),
            (3, 1, 8),
            (1, 1, 2),
            (usize::MAX, 1, 8),
            (1, usize::MAX, 8),
        ] {
            assert_eq!(
                t.apply_image(PixelFormat::Rgb8, &mut short, w, h, s),
                Err(Error::BufferLength)
            );
        }
        t.apply_image(PixelFormat::Rgb8, &mut short, 0, 9, 0)
            .unwrap();
        t.apply_image(PixelFormat::Rgb8, &mut short, 4, 0, 99)
            .unwrap();
        assert_eq!(short, [0; 13]);
    }

    #[test]
    fn unsupported_and_rejected() {
        let l = Limits::default();
        let mut d = shaper(4, curv(&[]));
        d[12..16].copy_from_slice(b"link");
        assert_eq!(
            Transform::to_srgb(&parse(&d), Intent::Perceptual, &l).unwrap_err(),
            Error::Unsupported("profile class")
        );
        let mut d = shaper(4, curv(&[]));
        d[16..20].copy_from_slice(b"CMYK");
        assert!(matches!(
            Transform::to_srgb(&parse(&d), Intent::Perceptual, &l),
            Err(Error::Profile(_))
        ));
        let d = file(4, b"RGB ", b"XYZ ", &[(b"D2B0", lut16())]);
        assert_eq!(
            Transform::to_srgb(&parse(&d), Intent::Perceptual, &l).unwrap_err(),
            Error::Unsupported("multiProcessElements")
        );
        let d = file(4, b"RGB ", b"XYZ ", &[]);
        assert!(matches!(
            Transform::to_srgb(&parse(&d), Intent::Perceptual, &l),
            Err(Error::Profile(_))
        ));
        let small = Limits {
            max_alloc: 64 << 10,
            ..l
        };
        let p = parse(&shaper(2, curv(&[0x0233])));
        assert_eq!(
            Transform::to_srgb(&p, Intent::Perceptual, &small).unwrap_err(),
            Error::AllocLimit
        );
    }
}
