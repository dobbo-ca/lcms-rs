# Dependencies

None in `[dependencies]` or `[build-dependencies]`, and no C code in the crate.

| Used for | What | Licence |
|---|---|---|
| the port | Little CMS 2.12 core, Copyright (c) 1998-2020 Marti Maria Saguer | MIT (text in `NOTICE`) |
| `pow` | musl 1.2.5 `pow.c` and tables, Copyright (c) 2018 Arm Limited | MIT (text in `NOTICE`) |
| CI oracle only | Little CMS 2.12 core, built from the pinned commit, never linked into the crate | MIT |
| fuzz crate only | `libfuzzer-sys` | (MIT OR Apache-2.0) AND NCSA |
