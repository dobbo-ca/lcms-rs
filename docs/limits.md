# Limits

| Field | Default | Meaning | Error |
|---|---|---|---|
| `max_alloc` | 256 MiB | bytes one call may allocate | `Error::AllocLimit` |
| `max_profile` | 64 MiB | bytes of one profile | `Error::ProfileSize` |

- Every allocation is booked against `max_alloc` before it is made. The booking of a call is not
  given back before the call ends, so the sum of all allocations of the call stays under the limit.
- `try_reserve_exact` is used for the buffers: a size within the limit that the allocator refuses is
  `Error::OutOfMemory`.
- No thread is spawned.
