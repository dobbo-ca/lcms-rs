# Decisions

1. Licence: MIT, the licence of the upstream code. The upstream notice is in `NOTICE`.
2. The upstream plugins (`fast_float`, `threaded`) are GPL. They are not read, fetched or built: CI
   checks out only `src/`, `include/` and `testbed/` of the pinned commit.
3. The crate spawns no thread, so `Limits` has no `max_threads` field.
4. `max_alloc` counts the sum of all allocations of a call, not the peak: nothing has to be given
   back, and the sum is never below the peak.
5. `Profile::srgb` takes `&Limits` and returns a `Result`, because its curve has an 8 KiB table.
6. `pow` is a port (musl), not the libm of the host, so the tables do not depend on the host.
7. The reference build has `-ffp-contract=off` (parity.md). The compiler default differs on arm64
   only, and only in how it rounds intermediate values.
8. No parsed tags are kept in a `Profile`; black point detection reads its tags again. That
   costs time when a transform is made, and keeps a `Profile` small and immutable.
9. The one-pixel cache of lcms2 is not ported. It cannot change a result.
10. Gray profiles and gray pixels are a later step, if they are wanted.
11. Each speed change has its own PR and A/B run. The PRs were stacked, so that the full parity gate
    ran once on the tip, and each stack went to main as one squash commit.
12. Dropped after a measurement (under 1%, or slower on one architecture): a fixed 3 x 3 matrix stage,
    a tetrahedral loop of fixed length, a CLUT stage for 3 channels in and out.
13. The speed work stopped when the last trials were in the range of 1% to 2% on the path with
    `NOOPTIMIZE`. No case is slower than lcms2 C in the final run (benchmarks.md).
