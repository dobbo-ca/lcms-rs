# Safety

- `#![deny(unsafe_code)]`; the only `unsafe` is in `src/simd.rs`.
- Non-test code denies `clippy::unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`.
- Profile bytes are hostile. Offsets and sizes use checked arithmetic, and every allocation is booked
  against `Limits::max_alloc` first (see limits.md).

## `unsafe` inventory

| Where | What | Why it is sound | Tests |
|---|---|---|---|
| `simd::clut`, `simd::shaper` | the call of the AVX2, AVX-512 or NEON kernel (`#[target_feature]`, safe code inside) | `Tier::Avx2`, `Tier::Avx512` and `Tier::Neon` are made only by `simd::kernels`, which found the feature on the host | `opt::tests::words_equal_the_reference` and `shaper_kernels_agree`, the fuzz targets, the parity gate (with and without SIMD) |

The kernels have no pointer and no unchecked index: they load from arrays through integers.
`LCMS_SIMD=scalar` (read once) turns them off; CI runs the tests both ways.
The unit test of the CLUT kernels runs every tier of the host and prints them. Some CI hosts have no
AVX-512, so the required check `avx512-sde` runs the unit tests under Intel SDE and fails if the
AVX-512 kernel did not run. The summary of each parity part says whether its host has AVX-512.
