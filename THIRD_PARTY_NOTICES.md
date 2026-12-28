# Third-party notices

`welcome-render` is licensed under GPL-3.0-only. It is built with the following
open-source components. All of them are compatible with GPL-3.0-only.

## Runtime Rust crates

| Crate | License |
|---|---|
| `tiny-skia`, `tiny-skia-path` | BSD-3-Clause |
| `fast_image_resize` | MIT OR Apache-2.0 |
| `fontdb`, `ttf-parser` | MIT (fontdb), MIT OR Apache-2.0 (ttf-parser, via fontdb) |
| `memmap2` | MIT OR Apache-2.0 |
| `harfrust` | MIT |
| `skrifa`, `read-fonts`, `font-types` | MIT OR Apache-2.0 |
| `unicode-bidi` | MIT OR Apache-2.0 |
| `unicode-segmentation` | MIT OR Apache-2.0 |
| `xxhash-rust` | BSL-1.0 |
| `zune-jpeg`, `zune-png`, `zune-core`, `zune-inflate` | MIT OR Apache-2.0 OR Zlib |
| `image-webp` | MIT OR Apache-2.0 |
| `jpeg-encoder` | (MIT OR Apache-2.0) AND IJG |
| `png` | MIT OR Apache-2.0 |
| `napi`, `napi-derive`, `napi-build`, `napi-sys` | MIT |

## Benchmark-only Rust crates (not shipped in the addon)

| Crate | License |
|---|---|
| `resvg`, `usvg` and their transitive dependencies | Apache-2.0 OR MIT |
| `base64` | MIT OR Apache-2.0 |

## Test fixtures

- **Onest** font, Copyright 2021 The Onest Project Authors, licensed under the
  SIL Open Font License 1.1. See `test/fixtures/fonts/OFL-Onest.txt`.
- Test images are generated locally with FFmpeg and contain no third-party
  artwork.
