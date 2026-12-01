# Fuzzing

`fuzz.yml`: weekly with all targets, and by dispatch with one, on x86_64 and arm64, with
AddressSanitizer.

| Target | What |
|---|---|
| `transform` | a hostile profile as source, destination or both; all intents and flags. No panic; a counting allocator checks that no call allocates more than `max_alloc` and that `apply` allocates nothing; alpha and padding bytes do not change; RGB and RGBA agree, and so do SIMD and scalar. |
| `differential` | this crate against lcms2 2.12 C in one process: the same profiles are accepted and the pixels are equal. `Error::Unsupported` and the limits are skipped. |

`differential` links the C library that the CI image builds (feature `oracle`); the crate itself never
does. That build starts variables that C leaves unset at 0 (parity.md, Differences).
