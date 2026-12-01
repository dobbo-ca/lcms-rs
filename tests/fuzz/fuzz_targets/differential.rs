//! This crate against lcms2 2.12 C (CI only, see .github/ci/Dockerfile): the same profiles are
//! accepted, and the pixels are equal. The C library is the build in which variables that C leaves
//! unset are 0 (docs/parity.md, Differences).
#![no_main]

use lcms::{Error, Flags, Intent, Limits, Profile, Transform, TransformOptions};
use libfuzzer_sys::fuzz_target;
use std::ffi::{c_int, c_uint, c_void};

#[link(name = "lcms2shim", kind = "static")]
#[link(name = "m")]
#[link(name = "pthread")]
unsafe extern "C" {
    fn lcms_shim(
        icc: *const c_void,
        n: c_uint,
        way: c_int,
        intent: c_int,
        flags: c_uint,
        px: *mut c_void,
        count: c_uint,
    ) -> c_int;
}

const BITS: [u32; 7] = [0x1, 0x10, 0x40, 0x100, 0x400, 0x800, 0x2000];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b], icc)) = data.split_first_chunk::<2>() else {
        return;
    };
    let mut bits = 0;
    for (i, f) in BITS.iter().enumerate() {
        if a >> i & 1 != 0 {
            bits |= f;
        }
    }
    let intent = usize::from(b & 3);
    let way = [0, 0, 1, 2][usize::from(b >> 2 & 3)];
    let mut rust: Vec<u8> = (0..=255u8)
        .flat_map(|v| [v, v, v, v, v.wrapping_mul(7), v.wrapping_mul(31) ^ a])
        .collect();
    let mut c = rust.clone();

    let limits = Limits::default();
    let options = TransformOptions {
        intent: Intent::ALL[intent],
        flags: Flags::from_bits(bits).unwrap(),
    };
    let t = Profile::parse(icc, &limits).and_then(|p| {
        let srgb = Profile::srgb(&limits)?;
        let (src, dst) = match way {
            0 => (&p, &srgb),
            1 => (&srgb, &p),
            _ => (&p, &p),
        };
        Transform::new(src, dst, &options, &limits)
    });
    let accepted = match t {
        Ok(t) => {
            t.apply_rgb8(&mut rust).unwrap();
            true
        }
        Err(Error::Profile(_)) => false,
        // Features and sizes that only lcms2 takes.
        Err(_) => return,
    };
    // SAFETY: `icc` and `c` are valid for the lengths given, and the shim keeps no pointer.
    let made = unsafe {
        lcms_shim(
            icc.as_ptr().cast(),
            icc.len() as c_uint,
            way,
            intent as c_int,
            bits,
            c.as_mut_ptr().cast(),
            (c.len() / 3) as c_uint,
        )
    };
    assert_eq!(accepted, made != 0, "accepted by Rust, by C");
    if accepted {
        assert!(rust == c, "pixels differ");
    }
});
