//! Allocation behaviour under a counting global allocator. One test fn on purpose: the counters are
//! process-wide, so no other test may run in this binary.

use lcms::{Error, Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Counting;
static TOTAL: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards every call to `System` unchanged and only adds bookkeeping.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        TOTAL.fetch_add(l.size(), SeqCst);
        CALLS.fetch_add(1, SeqCst);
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

fn put(d: &mut Vec<u8>, v: u32) {
    d.extend_from_slice(&v.to_be_bytes());
}

/// An RGB / Lab profile with an `mft2` A2B0 tag of `grid`^3 nodes and tables of `n` entries.
fn lut_profile(grid: u8, n: u16) -> Vec<u8> {
    let mut d = vec![0u8; 128];
    d[8] = 2;
    d[12..16].copy_from_slice(b"mntr");
    d[16..20].copy_from_slice(b"RGB ");
    d[20..24].copy_from_slice(b"Lab ");
    d[36..40].copy_from_slice(b"acsp");
    put(&mut d, 1);
    d.extend_from_slice(b"A2B0");
    put(&mut d, 144);
    let mut t = b"mft2\0\0\0\0".to_vec();
    t.extend_from_slice(&[3, 3, grid, 0]);
    for i in 0..9 {
        put(&mut t, if i % 4 == 0 { 65536 } else { 0 });
    }
    put(&mut t, u32::from(n) << 16 | u32::from(n));
    let table = |t: &mut Vec<u8>| {
        for _ in 0..3 {
            for i in 0..n {
                let v = (u32::from(i) * 65535 / u32::from(n - 1)) as u16;
                t.extend_from_slice(&v.to_be_bytes());
            }
        }
    };
    table(&mut t);
    let g = u32::from(grid);
    for i in 0..g * g * g {
        for k in [i / (g * g), i / g % g, i % g] {
            let v = (k * 65535 / (g - 1)) as u16;
            t.extend_from_slice(&v.to_be_bytes());
        }
    }
    table(&mut t);
    put(&mut d, t.len() as u32);
    d.extend_from_slice(&t);
    let n = d.len() as u32;
    d[..4].copy_from_slice(&n.to_be_bytes());
    d
}

/// Runs `f` and returns its result with the bytes allocated.
fn counted<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = TOTAL.load(SeqCst);
    let r = f();
    (r, TOTAL.load(SeqCst) - before)
}

#[test]
fn allocations_stay_under_the_limit() {
    let full = Limits::default();
    let srgb = Profile::srgb(&full).unwrap();
    for data in [lut_profile(17, 256), lut_profile(33, 4096)] {
        for flags in [
            Flags::NONE,
            Flags::HIGHRESPRECALC | Flags::CLUT_PRE_LINEARIZATION,
            Flags::NOOPTIMIZE,
        ] {
            let options = TransformOptions {
                intent: Intent::Perceptual,
                flags,
            };
            let mut max = 1 << 10;
            let mut done = false;
            while !done {
                let limits = Limits {
                    max_alloc: max,
                    ..full
                };
                let (p, n) = counted(|| Profile::parse(&data, &limits));
                assert!(n <= max, "parse: {n} > {max}");
                assert!(matches!(p, Ok(_) | Err(Error::AllocLimit)));
                let p = Profile::parse(&data, &full).unwrap();
                let (t, n) = counted(|| Transform::new(&p, &srgb, &options, &limits));
                assert!(n <= max, "transform: {n} > {max}");
                for src in [&p, &srgb] {
                    let (_, n) = counted(|| Transform::to_srgb_with(src, &options, &limits));
                    assert!(n <= max, "to_srgb_with: {n} > {max}");
                }
                match t {
                    Ok(t) => {
                        let mut row = vec![100u8; 4096 * 4];
                        let calls = CALLS.load(SeqCst);
                        for f in [PixelFormat::Rgba8, PixelFormat::Argb8] {
                            t.apply(f, &mut row).unwrap();
                        }
                        t.apply_rgb8(&mut row[..300]).unwrap();
                        t.apply_image(PixelFormat::Bgr8, &mut row, 10, 10, 40)
                            .unwrap();
                        assert_eq!(CALLS.load(SeqCst), calls, "apply allocated");
                        done = true;
                    }
                    Err(e) => assert_eq!(e, Error::AllocLimit),
                }
                max = max * 5 / 4;
            }
        }
    }
}
