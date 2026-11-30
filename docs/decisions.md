# Decisions

1. Licence: MIT, the licence of the upstream code. The upstream notice is in `NOTICE`.
2. The upstream plugins (`fast_float`, `threaded`) are GPL. They are not read, fetched or built: CI
   checks out only `src/`, `include/` and `testbed/` of the pinned commit.
3. The crate spawns no thread, so `Limits` has no `max_threads` field.
