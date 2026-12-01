# Benchmarks

`bench.yml` (main and dispatch): lcms2 2.12 C, the reference build of parity.md (gcc `-O2`, core
only), and this crate, in turns on the same host, one thread, the best of four rounds. `create` makes
a transform to sRGB; the rest converts an image of 256 x 256 or 512 x 512 pixels. With the input
`base`, the run also times another commit (A/B). Hosted runners differ: compare only numbers of one
run.

Run 46587243461 (7ae8991), Rust / C, below 1 is faster:

| Case | Xeon 6975P-C (AVX-512) | arm64, CPU part 0xd49 |
|---|---|---|
| matrix-shaper, `HIGHRESPRECALC`, RGB and ARGB | 0.270 to 0.286 | 0.312 to 0.332 |
| matrix-shaper, `HIGHRESPRECALC`, RGBA | 0.170 to 0.171 | 0.222 to 0.223 |
| CLUT, `HIGHRESPRECALC`, RGB and ARGB | 0.284 to 0.361 | 0.309 to 0.393 |
| CLUT, `HIGHRESPRECALC`, RGBA | 0.252 to 0.267 | 0.270 to 0.276 |
| matrix-shaper, `NOOPTIMIZE` | 0.427 to 0.534 | 0.539 to 0.629 |
| LUT, `NOOPTIMIZE` | 0.722 to 0.725 | 0.729 to 0.806 |
| create, matrix-shaper, `HIGHRESPRECALC` | 0.262 to 0.327 | 0.256 to 0.322 |
| create, LUT, `HIGHRESPRECALC` | 0.670 to 0.850 | 0.763 to 0.857 |
| create, `NOOPTIMIZE` | 0.282 to 0.754 | 0.321 to 0.813 |

In absolute numbers on the Xeon, 512 x 512 RGB: matrix-shaper 1.58 ns per pixel (C 5.69), CLUT 6.58
(C 22.91 for `mft2`, 21.38 for `mAB`).
