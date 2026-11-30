# Safety

- `#![forbid(unsafe_code)]`: there is no `unsafe` in the crate.
- Non-test code denies `clippy::unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`.
- Profile bytes are hostile. Offsets and sizes use checked arithmetic, and every allocation is booked
  against `Limits::max_alloc` first (see limits.md).
