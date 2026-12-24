# Parity with lcms2 2.12

The gate is `tests/parity/run.sh`, run by the `parity` jobs of `ci.yml` on native x86_64 and arm64
runners. `tests/parity/c/oracle.c` (lcms2, C) and `examples/oracle.rs` (this crate) convert the same
pixels in place and print a hash per (profile, way, intent, flags, format). The lines must be equal.

| Set | Profiles | Pixels | Intents and flags |
|---|---|---|---|
| sample | all | 39 624: a grid of 18^3, ramps, greys, random | all 4 intents; 12 flag sets to sRGB, 5 from sRGB, 5 from the profile to itself; the 4 formats |
| full | all | all 2^24 colours | to sRGB, all 4 intents, `HIGHRESPRECALC` and no flags |
| full, unoptimised | a subset | all 2^24 colours | to sRGB, perceptual, `NOOPTIMIZE` |
| mutated | deterministic mutations of the small profiles | 5 120 | 9 combinations |

Profiles: the files that `tests/parity/c/gen.c` makes (v2 and v4; matrix-shaper and LUT; gamma, table
and all `para` curves with odd sizes and extremes; `mft1`, `mft2`, `mAB`, `mBA` with every subset of
the parts; XYZ and Lab), the test profiles of the lcms2 repository (MIT), and the Compact ICC
Profiles (CC0). The last two are fetched in CI at pinned commits and are not in this repository.

The mutated set runs against a C build with AddressSanitizer.

A difference, a missing line, a C crash or sanitizer stop, and a time-out fail the gate. There is one
excuse for a difference, the rule `unset-destination-black-point` of
`run.sh`, for the mutated set only. It needs all of these, for that profile and combination:

1. MemorySanitizer stops a build of the C library with a use of an uninitialised value.
2. The top frame is `ComputeConversion` (cmscnvrt.c, the comparison at line 395), and the origin is its
   variable `BlackPointOut`.
3. The Rust result equals the result of a C build in which such variables are 0.

## Result

Run 46582434825, the same counts on x86_64 (three hosts with AVX-512) and arm64. No difference, no C
crash, no use of the excuse, nothing unsupported.

| Set | Profiles | Equal | Rejected by both |
|---|---|---|---|
| sample | 735 | 66 433 | 4 862 |
| full | 735 | 5 678 | 202 |
| full, unoptimised | 73 | 73 | 0 |
| mutated | 8 268 | 46 132 | 28 280 |

The sample lines are also equal with `LCMS_SIMD=scalar`. The artifacts of a run hold the counts per
profile group, intent and flags.

## Differences

- `unset-destination-black-point`: `cmsDetectDestinationBlackPoint` (cmssamp.c) returns at lines 417
  and 437 (no black point of its own, no round trip) without a value in `*BlackPoint`.
  `ComputeConversion` (cmscnvrt.c 392-398) ignores that and uses its unset variable. A damaged LUT
  profile as the output, with black point compensation, gets there. This crate takes (0, 0, 0), as
  the other failures of the detection do, so its result is the same on every host and run. The
  `mutated` part proves the unset read with MemorySanitizer on two profiles (x86_64; on arm64 it
  does not start, so no difference can be excused there). The gate has not needed the excuse so
  far.
- A CLUT with other than 1 or 3 inputs is `Error::Unsupported` as a table of the transform itself.
  Two RGB profiles fit such a table only if both are malformed.
- A `D2Bx` or `B2Dx` tag of the intent, or of the relative colorimetric intent where black point
  detection looks at it, is `Error::Unsupported`, also where it is damaged and lcms2 goes on.
- A profile of class `abst` is `Error::Unsupported`; lcms2 takes one with RGB device space as input.
- A `LinLerp1D` table of one entry: C reads one entry past the end with weight 0.
- `Limits`: a profile or a transform over the limits is an error.

## What the reference build is

gcc of Debian bookworm, `-O2 -fno-strict-aliasing -ffp-contract=off`, no plugins, the default fast
floor (`CMS_DONT_USE_FAST_FLOOR` not set), glibc `pow`.

- `-ffp-contract=off`: without it gcc joins a product and a sum into one fused multiply-add on
  arm64, where the result depends on the compiler and its version. Rust never does that. The
  reference does the same arithmetic on both architectures, and so does this crate. The arm64 report
  counts how many lines differ from a build with the compiler's default.
- `pow`: the only libm function in the paths in scope. glibc has variants with and without fused
  multiply-add and picks one at run time, so lcms2 itself can differ between hosts in the last bit
  of a `pow`. This crate has its own `pow` (musl's, without fused multiply-add), which is the same
  on every host. No output difference came from it in the gate.
- `(int)` of a `double` that is out of range is undefined in C. The crate does what the hardware
  conversion of the target does, so on such (hostile) profiles x86_64 and arm64 differ, as the C
  library does.
- `int` overflow in the interpolation and the 1.14 matrix wraps.
