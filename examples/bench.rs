//! The Rust side of the benchmark: the same work and output as tests/parity/c/bench.c.
//!
//! `bench SECONDS PROFILE...`

use lcms::{Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};
use std::hint::black_box;
use std::time::Instant;

/// As `image` in bench.c.
fn image(size: usize, photo: bool, format: PixelFormat) -> Vec<u8> {
    let mut v = Vec::with_capacity(size * size * format.bytes());
    let mut s = 88_172_645_463_325_252u64;
    for y in 0..size {
        for x in 0..size {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            if photo {
                let n = (s >> 40) as usize;
                v.push((x * 200 / size + 20 + n % 4) as u8);
                v.push((y * 200 / size + 30 + n / 4 % 4) as u8);
                v.push(((x + y) * 100 / size + 25 + n / 16 % 4) as u8);
            } else {
                v.extend([(s >> 16) as u8, (s >> 32) as u8, (s >> 48) as u8]);
            }
            if format.bytes() == 4 {
                v.push(255);
            }
        }
    }
    v
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let [_, seconds, files @ ..] = &args[..] else {
        return Err("usage: bench SECONDS PROFILE...".into());
    };
    let seconds: f64 = seconds.parse()?;
    let limits = Limits::default();
    for f in files {
        let data = std::fs::read(f)?;
        let base = f.rsplit('/').next().unwrap_or(f);
        for (name, flags) in [
            ("highres", Flags::HIGHRESPRECALC),
            ("noopt", Flags::NOOPTIMIZE),
        ] {
            let options = TransformOptions {
                intent: Intent::Perceptual,
                flags,
            };
            let make = || {
                let p = Profile::parse(&data, &limits)?;
                Transform::to_srgb_with(&p, &options, &limits)
            };
            let mut best = f64::INFINITY;
            let start = Instant::now();
            while start.elapsed().as_secs_f64() < seconds / 2.0 {
                let t0 = Instant::now();
                black_box(make()?);
                best = best.min(t0.elapsed().as_secs_f64());
            }
            println!("{base} {name} create (ms)\t{:.4}", best * 1e3);
            let t = make()?;
            let cases = [
                ("rgb", PixelFormat::Rgb8, true, 256),
                ("rgb", PixelFormat::Rgb8, true, 512),
                ("rgb", PixelFormat::Rgb8, false, 256),
                ("rgba", PixelFormat::Rgba8, true, 256),
                ("argb", PixelFormat::Argb8, true, 256),
            ];
            let n = if name == "noopt" { 1 } else { cases.len() };
            for &(fmt, format, photo, size) in &cases[..n] {
                let src = image(size, photo, format);
                let mut buf = src.clone();
                let mut best = f64::INFINITY;
                let start = Instant::now();
                while start.elapsed().as_secs_f64() < seconds {
                    buf.copy_from_slice(&src);
                    let t0 = Instant::now();
                    t.apply_image(
                        format,
                        black_box(&mut buf),
                        size,
                        size,
                        size * format.bytes(),
                    )?;
                    best = best.min(t0.elapsed().as_secs_f64());
                    black_box(&buf);
                }
                let kind = if photo { "photo" } else { "random" };
                println!(
                    "{base} {name} {fmt} {kind} {size}\t{:.4}",
                    best * 1e9 / (size * size) as f64
                );
            }
        }
    }
    Ok(())
}
