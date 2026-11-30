# Limits

| Field | Default | Meaning | Error |
|---|---|---|---|
| `max_alloc` | 256 MiB | bytes one call may allocate | `Error::AllocLimit` |
| `max_profile` | 64 MiB | bytes of one profile | `Error::ProfileSize` |

- Every allocation is booked against `max_alloc` before it is made. The booking of a call is not
  given back before the call ends, so the sum of all allocations of the call stays under the limit.
  `tests/alloc.rs` checks it with a counting allocator.
- `try_reserve_exact` is used for the buffers: a size within the limit that the allocator refuses is
  `Error::OutOfMemory`. Small lists (stages, three curves) are booked with a fixed amount.
- A table or CLUT is allocated only after the bytes for it were found in the profile.
- Tags: at most 100, as in lcms2. CLUT grids: 2 to 255 points. Curves: at most 32767 entries.
- The time to make a transform is bounded: at most 49^3 + 3 * 4096 evaluations of a pipeline of a few
  stages, and 3 table inversions of 4096 * 32767 steps.
- No thread is spawned.
