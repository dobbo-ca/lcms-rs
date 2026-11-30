# Design

The reference is the core of Little CMS 2.12 (`src/`, `include/`; commit
924a020d09bfe468c665467caf24aadeb41ff77c). For the profiles, intents and flags in scope the output
bytes equal those of `cmsDoTransform` (see parity.md).

| Module | Upstream | What |
|---|---|---|
| `num.rs` | lcms2_internal.h, cmsplugin.c | the fast floor, saturation, fixed point |
| `pow.rs` | musl `pow.c` | `pow`, the same on every host |
| `matrix.rs` | cmsmtrx.c, cmswtpnt.c | 3 x 3 matrices, the sRGB colorants |
| `curve.rs` | cmsgamma.c | tables and parametric curves |
| `interp.rs` | cmsintrp.c | 16-bit CLUT interpolation |
| `pipeline.rs` | cmslut.c, cmspcs.c | stages, float pipelines |
| `io.rs`, `profile.rs` | cmsio0.c, cmstypes.c, cmsvirt.c | header, tags, the sRGB profile |
| `link.rs` | cmsio1.c, cmscnvrt.c | the pipeline of two profiles |
| `blackpoint.rs` | cmssamp.c | black point detection |
| `opt.rs` | cmsopt.c | the optimisations for 8-bit RGB |
| `transform.rs` | cmsxform.c, cmspack.c | transforms and pixel formats |

A transform ends as one of five evaluators (`opt::Eval`): the identity, three byte tables, the 1.14
matrix-shaper, a CLUT indexed by bytes, or the float pipeline. The inputs are bytes, so the first
curves, the matrix products and the CLUT positions of the 256 values of each channel are tables.

Profiles are read as lcms2 reads them: parsing takes the header and the tag directory, and a
transform reads the tags that it needs. A damaged tag that no transform reads does no harm.
