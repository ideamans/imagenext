# imagenext-codec

WebP and AVIF encoding for [image/next](../../README.md).

- **Untrusted input is decoded in memory-safe Rust** ([zune-jpeg], [png], [gif]; ICC
  profiles by [moxcms]).
  No C parser ever sees the input bytes; the bundled C encoders (libwebp 1.6.0,
  libavif 1.4.1 + aom 3.13.2) only receive decoded pixels.
- **Encoder settings follow `cwebp`, `gif2webp` and `avifenc`**, using the use cases
  proven in modernimage-lite. The output is close to those tools, not byte-identical
  (the JPEG decoder differs); see [Equivalence](#equivalence).
- **The output looks like the original in a browser.** Orientation (JPEG EXIF, PNG eXIf),
  CMYK and grayscale profiles and PNG gAMA + cHRM are baked into the pixels; an RGB ICC
  profile is kept (or converted to sRGB with `IccPolicy::ConvertToSrgb`). EXIF and XMP are
  dropped. Inputs that cannot be converted faithfully are refused so the original is served.
  Every case is listed in [VARIATIONS.md](VARIATIONS.md).
- Runs in-process: decoder panics become errors, and size limits stop decompression bombs.

[zune-jpeg]: https://crates.io/crates/zune-jpeg
[png]: https://crates.io/crates/png
[gif]: https://crates.io/crates/gif
[moxcms]: https://crates.io/crates/moxcms

## Use cases

| Function | Input | Equivalent command line |
|---|---|---|
| `to_webp(data, Mode::Lossy { quality }, ..)` | JPEG, PNG | `cwebp -q <quality> -metadata icc [-mt]` |
| `to_webp(data, Mode::Lossless, ..)` | JPEG, PNG | `cwebp -lossless -metadata icc [-mt]` |
| `to_webp(data, _, ..)` | GIF (animated or still) | `gif2webp [-mt]` (always lossless) |
| `to_avif(data, Preset::Balanced, q, ..)` | JPEG, PNG | `avifenc -q q -s 6 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| `to_avif(data, Preset::Compact, q, ..)` | JPEG, PNG | `avifenc -q q -s 0 -d 10 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| `to_avif(data, Preset::Fast, q, ..)` | JPEG, PNG | `avifenc -q q -s 9 --yuv 420 --cicp 1/13/6 --tilerowslog2 6 --tilecolslog2 6 -a tune=ssimulacra2` |

`Error::Unsupported` means "serve the original": GIF to AVIF, animated PNG, HDR PNG (cICP
PQ / HLG), and JPEGs zune-jpeg cannot decode faithfully (arithmetic coding, 12-bit, lossless,
sampling factor 4).

```rust
use imagenext_codec::{avif::Preset, to_avif, to_webp, webp::Mode, Options};

let jpeg = std::fs::read("photo.jpg")?;
let opts = Options::default(); // 50 Mpx limit, multi-threaded
let webp = to_webp(&jpeg, Mode::Lossy { quality: 80.0 }, &opts)?;
let avif = to_avif(&jpeg, Preset::Balanced, 80, &opts)?;
std::fs::write("photo.webp", &webp.data)?;
println!("{:?}", avif.notes); // e.g. [ExifDropped, IccKept, OrientationApplied(6)]
```

## Building

```sh
git submodule update --init --recursive
cargo build --release -p imagenext-codec
```

`build.rs` builds libwebp, aom and libavif from `deps/` with CMake (Ninja is used when
present). x86 builds of aom want `nasm`; without it aom is built without SIMD (slow).

## Equivalence

`tests/equivalence.rs` encodes every fixture with imagenext-codec and with a reference,
then compares perceptual quality against the source (SSIMULACRA2) and file size.

```sh
# Reference for AVIF: modernimage-lite built with WITH_AVIF=1 (same libavif/aom).
INX_REF_MODERNIMAGE=/path/to/modernimage-lite \
  cargo test --release -p imagenext-codec --test equivalence -- --nocapture
```

Reference tools come from `PATH` or `INX_REF_CWEBP`, `INX_REF_GIF2WEBP`,
`INX_REF_AVIFENC`, `INX_REF_MODERNIMAGE`, `INX_REF_MAGICK` (`none` disables one).
Missing tools skip their comparisons.

Acceptance criteria: per case, at most 3.5 points lower and at most 10 % larger; over the
corpus, mean score delta >= -0.3 and total size ratio <= 1.01.

Measured on 2026-11-28 (macOS arm64):

| Comparison | Cases | Mean score delta | Total size ratio | Notes |
|---|---|---|---|---|
| WebP lossy vs `cwebp` 1.6.0 (q50/80/95) | 72 | +0.018 | 1.0025 | PNG input: identical bytes |
| WebP lossless vs `cwebp -lossless` | 24 | (exact) | 0.9995 | decoded pixels equal the source |
| AVIF vs modernimage-lite (3 presets, q80) | 64 | -0.020 | 1.0003 | PNG input: identical bytes |
| GIF vs `gif2webp` 1.6.0 | 5 | (exact) | 1.000 | identical frames, timings, loop count |

Known differences:

- **JPEG decoding.** zune-jpeg and libjpeg differ by at most 3 levels per channel
  (SSIMULACRA2 94-98 between the two decodes of the fixtures).
- **4:2:0 JPEG with the Fast preset.** avifenc copies the JPEG's YUV planes when the
  requested format matches; we always convert from RGB. Small, sharp images lose up
  to ~3 points (the 80x48 marker fixture).
- **EXIF orientation.** We rotate the pixels; avifenc stores `irot`/`imir` and cwebp
  ignores the orientation.
- **XMP.** gif2webp keeps XMP by default; we never write it.
- **Color.** Profiles are applied by moxcms where avifenc / cwebp would copy them; see
  [VARIATIONS.md](VARIATIONS.md).

## Variations

`tests/variations.rs` synthesizes each kind of input (JPEG with jpeg-encoder, PNG with png,
profiles with moxcms) and compares lossless WebP output with ImageMagick/lcms2 rendering of the
original. See [VARIATIONS.md](VARIATIONS.md) for the matrix and measured results.

## Robustness

`tests/robustness.rs` runs a deterministic mutation sweep (2,560 inputs: truncations, bit flips, byte
overwrites) over the fixtures: every input must return `Ok` or `Err` within 10 s. It also
checks the pixel, frame and WebP dimension limits.

## License

MIT. The bundled libwebp, libavif and aom are BSD-licensed (aom also comes with the
AOMedia Patent License 1.0).
