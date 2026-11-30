//! The Rust side of the parity gate: prints the same lines as tests/parity/c/oracle.c.
//!
//! `oracle MODE FILE...`

use lcms::{Error, Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};
use std::io::Write;

const POST: u32 = 0x1;
const PRE: u32 = 0x10;
const NOCACHE: u32 = 0x40;
const NOOPT: u32 = 0x100;
const HIGH: u32 = 0x400;
const LOW: u32 = 0x800;
const BPC: u32 = 0x2000;

fn hash(p: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in p.chunks(8) {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        h = (h ^ u64::from_le_bytes(w)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 32;
    }
    h
}

/// As `make_pixels` in oracle.c.
fn pixels(mode: &str) -> Vec<[u8; 3]> {
    let mut q = Vec::new();
    if mode.starts_with("full") {
        q.extend((0..1u32 << 24).map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8]));
        return q;
    }
    let small = mode == "small" || mode.starts_with("one:");
    if !small {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    q.push([r, g, b]);
                }
            }
        }
    }
    for v in 0..=255 {
        q.extend([[v, v, v], [v, 0, 0], [0, v, 0], [255, 255, v]]);
    }
    let mut s = 88_172_645_463_325_252u64;
    for _ in 0..if small { 4096 } else { 32768 } {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        q.push([(s >> 16) as u8, (s >> 32) as u8, (s >> 48) as u8]);
    }
    q
}

struct Run<'a> {
    name: &'a str,
    profile: Result<Profile, Error>,
    srgb: Profile,
    pixels: &'a [[u8; 3]],
    work: Vec<u8>,
    limits: Limits,
    out: &'a mut dyn Write,
}

impl Run<'_> {
    fn one(&mut self, way: char, intent: usize, flags: u32, fmt: usize) -> std::io::Result<()> {
        let names = ["rgb", "bgr", "rgba", "argb"];
        let formats = [
            PixelFormat::Rgb8,
            PixelFormat::Bgr8,
            PixelFormat::Rgba8,
            PixelFormat::Argb8,
        ];
        let name = names[fmt];
        write!(
            self.out,
            "{}\t{way}\t{intent}\t{flags:04x}\t{name}\t",
            self.name
        )?;
        let options = TransformOptions {
            intent: Intent::ALL[intent],
            flags: Flags::from_bits(flags).unwrap(),
        };
        let t = self.profile.as_ref().map_err(|e| *e).and_then(|p| {
            let (src, dst) = match way {
                'F' => (&self.srgb, p),
                'S' => (p, &self.srgb),
                _ => (p, p),
            };
            Transform::new(src, dst, &options, &self.limits)
        });
        let t = match t {
            Ok(t) => t,
            Err(Error::Profile(_)) => return writeln!(self.out, "ERR"),
            Err(Error::Unsupported(_)) => return writeln!(self.out, "UNSUPPORTED"),
            Err(_) => return writeln!(self.out, "LIMIT"),
        };
        self.work.clear();
        for (i, &[r, g, b]) in self.pixels.iter().enumerate() {
            let a = (i * 7) as u8;
            match fmt {
                0 => self.work.extend([r, g, b]),
                1 => self.work.extend([b, g, r]),
                2 => self.work.extend([r, g, b, a]),
                _ => self.work.extend([a, r, g, b]),
            }
        }
        let format = formats[fmt];
        for row in self.work.chunks_mut(4096 * format.bytes()) {
            t.apply(format, row).unwrap();
        }
        writeln!(self.out, "{:016x}", hash(&self.work))
    }

    fn run(&mut self, mode: &str) -> std::io::Result<()> {
        match mode {
            "full" => {
                for i in 0..4 {
                    self.one('S', i, HIGH, 0)?;
                    self.one('S', i, 0, 0)?;
                }
            }
            "full-noopt" => self.one('S', 0, NOOPT, 0)?,
            "sample" => {
                let s = [
                    HIGH,
                    NOOPT,
                    0,
                    NOCACHE,
                    BPC,
                    HIGH | BPC,
                    LOW,
                    NOOPT | BPC,
                    PRE,
                    POST,
                    PRE | POST,
                    HIGH | PRE | POST,
                ];
                for i in 0..4 {
                    for &f in &s {
                        self.one('S', i, f, 0)?;
                    }
                    for &f in &s[..5] {
                        self.one('F', i, f, 0)?;
                        self.one('P', i, f, 0)?;
                    }
                }
                for f in 1..4 {
                    self.one('S', 0, HIGH, f)?;
                    self.one('S', 0, NOOPT, f)?;
                    self.one('S', 1, 0, f)?;
                }
            }
            // one:WAY:INTENT:FLAGS:rgb
            one if one.starts_with("one:") => {
                let part: Vec<&str> = one.split(':').collect();
                let flags = u32::from_str_radix(part[3], 16).unwrap();
                let way = part[1].chars().next().unwrap();
                self.one(way, part[2].parse().unwrap(), flags, 0)?;
            }
            _ => {
                let s = [
                    (0, 0),
                    (0, HIGH),
                    (0, NOOPT),
                    (1, BPC),
                    (3, 0),
                    (2, PRE | POST),
                ];
                for (i, f) in s {
                    self.one('S', i, f, 0)?;
                }
                self.one('F', 0, 0, 0)?;
                self.one('F', 1, BPC, 0)?;
                self.one('P', 3, NOOPT, 0)?;
            }
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let [_, mode, files @ ..] = &args[..] else {
        return Err("usage: oracle MODE FILE...".into());
    };
    let pixels = pixels(mode);
    let limits = Limits::default();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for f in files {
        let data = std::fs::read(f)?;
        let mut r = Run {
            name: f.rsplit('/').next().unwrap_or(f),
            profile: Profile::parse(&data, &limits),
            srgb: Profile::srgb(&limits)?,
            pixels: &pixels,
            work: Vec::new(),
            limits,
            out: &mut out,
        };
        r.run(mode)?;
    }
    Ok(())
}
