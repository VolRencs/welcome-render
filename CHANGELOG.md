# Changelog

## 2.0.1

- Load system font files lazily on first glyph use instead of mmap-ing every
  system font during renderer construction. Initialization with
  `systemFonts: true` is back to ~18 ms (was ~50 ms); user-provided fonts are
  still validated eagerly at construction.
- Added direct `memmap2` dependency and documented it in third-party notices.
- Removed the extra `fs::read` fallback from the mmap font loader.

## 2.0.0

Breaking release with a rewritten text pipeline, automatic content-addressed
caches and stricter validation.

- Migrated text shaping and outlining from archived `rustybuzz` + `ttf-parser`
  to `harfrust` (HarfBuzz 15.2) + `skrifa`/Fontations (`Font` model). Fonts are
  parsed once and shared between shaping, outlines, color glyphs and bitmaps.
- Added color emoji support: COLR v0/v1 (solid fills, linear/radial gradients,
  clips, transforms, layers and compositing, best effort), CBDT bitmap strikes
  (PNG and BGRA) and sbix PNG strikes. System font fallback now includes color
  emoji families before monochrome emoji. SVG-in-OpenType glyphs and monochrome
  `EBDT` masks are not rendered.
- Fallback segmentation now uses grapheme clusters instead of individual
  scalar values, keeping emoji sequences and combining marks in one face.
- Text layouts cache prebuilt vector paths and rasterized color emoji sprites
  instead of re-outlining glyphs on every render.
- Added SIMD-accelerated resizing through `fast_image_resize` (Lanczos3) for
  normalization, background cover fitting and avatar sprites. This also fixes
  the biased overlapping box windows in the old normalizer.
- New content-addressed caches keyed by xxh3-128 hashes of the actual input
  bytes: composited background canvases, decoded/clipped avatar sprites and
  complete encoded PNG/JPEG results. `backgroundKey` was removed; stale cache
  hits for changed bytes and broken backgrounds are no longer possible.
  New options: `outputCacheBytes` (default 32 MiB) and `avatarCacheBytes`
  (default 16 MiB).
- Binary inputs use zero-copy `Uint8Array` (accepting Node `Buffer` too) in
  sync and async paths; backgrounds, avatars and normalized images are no
  longer copied before queueing.
- Moved validation into Rust: integer/range checks for options, dimensions,
  quality, weight and normalization options; invalid avatar ellipses are
  reported instead of being swallowed as decode failures; text length is
  checked before allocating; NAPI conversion errors map to `INVALID_ARGUMENT`.
- Slimmed the JS facade (file loading, `RenderError`, disposal); public
  typings updated, with `weight` validated in `1..=1000` and null optional
  fields still accepted.
- Replaced the benchmark baseline `@resvg/resvg-js` 2.6.2 (bundled resvg 0.34)
  with a local Rust benchmark crate against `resvg` 0.51.0 with preloaded
  Fontations fonts. The old condition-key benchmark setup was also fixed.
- Updated Rust toolchain to 1.101.0, Node.js requirement to >= 26.15.0,
  `napi` 3.18 / `napi-derive` 3.9 / `napi-build` 2.8, `zune-jpeg` 0.5.19,
  `zune-png` 0.5.4, `@napi-rs/cli` 3.13, TypeScript 7.1.2 and pnpm lockfile.
- Refreshed README, third-party notices and CI toolchain versions.

## 1.0.0

- First stable release. Public API, scene fields and error codes remain
  compatible with 0.3.0 for valid inputs.
- Updated `napi`, `napi-derive`, `napi-build`, `image-webp` and transitive
  crates; Rust toolchain raised to 1.100.1.
- Updated `@napi-rs/cli`, `@types/node`, pnpm and Node toolchain versions.
- Added early validation for `probeImage` and `normalizeImage` inputs and
  options; invalid values now consistently throw `INVALID_ARGUMENT`.
- Widened binary input types to `Uint8Array` while keeping `Buffer` outputs.
- Centralized alpha blending, cover fitting and JPEG quality handling.
- Renamed the internal `png_encode` module to `encode`; deduplicated RGB
  conversion.
- Added tests for image input validation and the shared rendering helpers.
- `pnpm pack` now runs the full check suite before packaging.

## 0.3.0

- Rust toolchain and MSRV raised to 1.100; updated `napi`, `napi-derive` and
  transitive crates.
- Typed internal error codes; the public error-code strings are unchanged.
- Scene and renderer-option validation now consistently throws `RenderError`.
- Added `Symbol.asyncDispose` for `await using`.
- Reworked the background cache into a lazy LRU without O(n) list scans.
- Deduplicated dimension fitting, output-format/quality parsing and RGB
  conversion.
- Switched pixel loops to `slice::as_chunks` and removed the obsolete Clippy
  allowance.
- Reduced allocations in text shaping and removed per-character strings.
- Updated CI actions, added locked dependency checks, `--locked` cargo runs and
  release packaging without a duplicate prepack.
- Refreshed README, changelog and third-party notices; added `jpeg-encoder`
  licensing information.

## 0.2.0

- Added `probeImage` and `normalizeImage`.
- Added JPEG output through `format`/`quality`.
- Applied EXIF orientation to JPEG backgrounds and normalized images.
- Added `strictBackground`.
- Added `backgroundFailures` and `avatarFailures` statistics.
- Cached composited backgrounds through `Arc`.
- Scaled mismatched backgrounds with cover cropping.

## 0.1.0

- Native scene compositor for welcome images: background, overlay, ellipse
  avatar and text.
- PNG, JPEG and WebP decoders; RGB PNG output.
- Onest loading plus optional system-font fallback for CJK, Arabic, Hebrew and
  other scripts.
- LRU cache for decoded backgrounds; warm cache hits skip background decoding.
- Cache entries are shared through `Arc`, so cold misses do not clone the
  composited canvas.
- Failed background decodes fall back to the gradient without poisoning the
  cache.
- Panics from decoders/render code are contained and returned as JS errors.
- Async rendering through the libuv thread pool.
- ESM-only public API with `fromFiles`, `RenderError`, `Symbol.dispose` and
  typed scene definitions.
- Linux x64 (glibc) prebuilt addon, GitHub Release packaging and CI.
