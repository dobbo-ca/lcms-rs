//! A hostile profile, as source and as destination, all intents and flags: no panic, the bytes that
//! a call allocates stay under its limit, and the alpha and padding bytes stay.
#![no_main]

use lcms::{Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};
use libfuzzer_sys::fuzz_target;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static TOTAL: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards every call to `System` unchanged and only adds bookkeeping.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        TOTAL.fetch_add(l.size(), Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Runs `f`, which may allocate `max` bytes.
fn capped<T>(max: usize, f: impl FnOnce() -> T) -> T {
    let before = TOTAL.load(Relaxed);
    let r = f();
    let n = TOTAL.load(Relaxed) - before;
    assert!(n <= max, "{n} bytes allocated, limit {max}");
    r
}

const BITS: [u32; 7] = [0x1, 0x10, 0x40, 0x100, 0x400, 0x800, 0x2000];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b], icc)) = data.split_first_chunk::<2>() else {
        return;
    };
    let big = Limits {
        max_alloc: 32 << 20,
        max_profile: 1 << 20,
    };
    // Sometimes a limit that a transform reaches halfway.
    let limits = Limits {
        max_alloc: if b & 0x80 != 0 {
            600_000
        } else {
            big.max_alloc
        },
        ..big
    };
    let Ok(p) = capped(limits.max_alloc, || Profile::parse(icc, &limits)) else {
        return;
    };
    let srgb = Profile::srgb(&big).unwrap();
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
    let t = if b >> 2 & 3 == 0 {
        capped(limits.max_alloc, || {
            Transform::to_srgb_with(&p, &options, &limits)
        })
    } else {
        capped(limits.max_alloc, || {
            Transform::new(src, dst, &options, &limits)
        })
    };
    let Ok(mut t) = t else {
        return;
    };
    let mut rgb: Vec<u8> = (0..=255u8)
        .flat_map(|v| [v, v.wrapping_mul(7), v.wrapping_mul(31) ^ a])
        .collect();
    let mut rgba: Vec<u8> = rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], b]).collect();
    let mut scalar = rgb.clone();
    capped(0, || {
        t.apply_rgb8(&mut rgb).unwrap();
        t.apply_image(PixelFormat::Rgba8, &mut rgba, 15, 16, 64)
            .unwrap();
    });
    t.without_simd();
    t.apply_rgb8(&mut scalar).unwrap();
    assert!(rgb == scalar, "SIMD and scalar differ");
    for (y, (c, d)) in rgb.chunks(48).zip(rgba.chunks(64)).enumerate() {
        for x in 0..15 {
            assert_eq!(c[3 * x..3 * x + 3], d[4 * x..4 * x + 3], "{x} {y}");
            assert_eq!(d[4 * x + 3], b);
        }
        assert_eq!(d[63], b);
    }
});
