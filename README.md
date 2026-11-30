# lcms-rs

Converts 8-bit RGB pixels from an embedded ICC profile to sRGB (or to another RGB profile), with
the same bytes as the core of Little CMS 2.12 for the same intent and flags. A port of that core to
Rust, with strict resource limits and no C dependency. MIT; see `NOTICE`.

Status: under construction. The table says what works on `main`.

| Step | State |
|---|---|
| Repository, CI, limits | done |
| ICC parser and fuzz target | not yet |
| Matrix-shaper profiles, intents, black point compensation | not yet |
| LUT profiles (lut8, lut16, mAB, mBA) | not yet |
| Parity gates against lcms2 2.12 C | not yet |
| SIMD | not yet |

## Scope

- Profiles: ICC v2 and v4 with RGB device space (matrix-shaper and LUT), PCS XYZ or Lab.
- All four intents; flags 0, `NOOPTIMIZE`, `NOCACHE`, `BLACKPOINTCOMPENSATION`, `HIGHRESPRECALC`,
  `LOWRESPRECALC`, `CLUT_PRE_LINEARIZATION`, `CLUT_POST_LINEARIZATION`.
- 8-bit RGB, RGBA, ARGB and BGR, in place.
- Not in scope: CMYK, named colours, device links, proofing, gamut check, `multiProcessElements`,
  profile writing. They give `Error::Unsupported`, never a wrong colour.

## Docs

- [docs/design.md](docs/design.md): how the crate maps to lcms2
- [docs/decisions.md](docs/decisions.md): choices, and why
- [docs/limits.md](docs/limits.md): `Limits`, booking, errors
- [docs/safety.md](docs/safety.md): hostile input, `unsafe` inventory
- [docs/dependencies.md](docs/dependencies.md): no dependencies; sources and licences
- [docs/benchmarks.md](docs/benchmarks.md): benchmarks
