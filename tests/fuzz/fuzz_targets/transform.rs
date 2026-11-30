//! A hostile profile, as source and as destination, all intents and flags: no panic, no allocation
//! over the limit, and the alpha and padding bytes stay.
#![no_main]

use lcms::{Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};
use libfuzzer_sys::fuzz_target;

const BITS: [u32; 7] = [0x1, 0x10, 0x40, 0x100, 0x400, 0x800, 0x2000];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b], icc)) = data.split_first_chunk::<2>() else {
        return;
    };
    let limits = Limits {
        max_alloc: 32 << 20,
        max_profile: 1 << 20,
    };
    let Ok(p) = Profile::parse(icc, &limits) else {
        return;
    };
    let srgb = Profile::srgb(&limits).unwrap();
    let mut bits = 0;
    for (i, f) in BITS.iter().enumerate() {
        if a >> i & 1 != 0 {
            bits |= f;
        }
    }
    let options = TransformOptions {
        intent: Intent::ALL[usize::from(b & 3)],
        flags: Flags::from_bits(bits).unwrap(),
    };
    let (src, dst) = match b >> 2 & 3 {
        0 | 1 => (&p, &srgb),
        2 => (&srgb, &p),
        _ => (&p, &p),
    };
    let Ok(t) = Transform::new(src, dst, &options, &limits) else {
        return;
    };
    let mut rgb: Vec<u8> = (0..=255u8)
        .flat_map(|v| [v, v.wrapping_mul(7), v.wrapping_mul(31) ^ a])
        .collect();
    let mut rgba: Vec<u8> = rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], b]).collect();
    t.apply_rgb8(&mut rgb).unwrap();
    t.apply_image(PixelFormat::Rgba8, &mut rgba, 15, 16, 64)
        .unwrap();
    for (y, (c, d)) in rgb.chunks(48).zip(rgba.chunks(64)).enumerate() {
        for x in 0..15 {
            assert_eq!(c[3 * x..3 * x + 3], d[4 * x..4 * x + 3], "{x} {y}");
            assert_eq!(d[4 * x + 3], b);
        }
        assert_eq!(d[63], b);
    }
});
