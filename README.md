# lcms-rs

Converts 8-bit RGB pixels from an embedded ICC profile to sRGB (or to another RGB profile), with
the same bytes as the core of Little CMS 2.12 for the same intent and flags. A port of that core to
Rust, with strict resource limits and no C dependency. MIT; see `NOTICE`.

Dependency: `lcms = { git = "https://github.com/dobbo-ca/lcms-rs", rev = "<sha>" }`

## Quick start

```rust
use lcms::{Flags, Intent, Limits, PixelFormat, Profile, Transform, TransformOptions};

// At most 16 MiB for each call.
let limits = Limits { max_alloc: 16 << 20, ..Limits::default() };
let profile = Profile::parse(&icc_bytes, &limits)?;
let options = TransformOptions { intent: Intent::Perceptual, flags: Flags::HIGHRESPRECALC };
// Make it once; it is Send + Sync and serves all threads.
let transform = Transform::to_srgb_with(&profile, &options, &limits)?;
transform.apply_rgb8(&mut row)?;
transform.apply_image(PixelFormat::Rgba8, &mut image, width, height, stride)?;
```

`Transform::to_srgb(&profile, intent, &limits)` is the form with no flags, and `Transform::new` takes
any two RGB profiles.

## Resource limits

| Field | Default | Meaning | Error |
|---|---|---|---|
| `max_alloc` | 256 MiB | bytes one call may allocate, in total | `Error::AllocLimit` |
| `max_profile` | 64 MiB | bytes of one profile | `Error::ProfileSize` |

The `apply` calls allocate nothing. No thread is spawned.

## Scope

- Profiles: ICC v2 and v4 with RGB device space (matrix-shaper, `mft1`, `mft2`, `mAB`, `mBA`), PCS
  XYZ or Lab.
- All four intents; flags 0, `NOOPTIMIZE`, `NOCACHE`, `BLACKPOINTCOMPENSATION`, `HIGHRESPRECALC`,
  `LOWRESPRECALC`, `CLUT_PRE_LINEARIZATION`, `CLUT_POST_LINEARIZATION`.
- 8-bit RGB, RGBA, ARGB and BGR, in place. The alpha byte does not change.
- Not in scope: gray and CMYK profiles, named colours, device links, abstract profiles, proofing,
  gamut check, `multiProcessElements`, profile writing. They give an error, never a wrong colour.

## Docs

- [docs/design.md](docs/design.md): how the crate maps to lcms2
- [docs/parity.md](docs/parity.md): the gate against lcms2 C, the reference build, the differences
- [docs/decisions.md](docs/decisions.md): choices, and why
- [docs/limits.md](docs/limits.md): `Limits`, booking, errors
- [docs/safety.md](docs/safety.md): hostile input, `unsafe` inventory
- [docs/dependencies.md](docs/dependencies.md): no dependencies; sources and licences
- [docs/benchmarks.md](docs/benchmarks.md): benchmarks
