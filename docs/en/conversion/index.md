---
title: Formats and encoders
description: The encoders image/next bundles, the cwebp / gif2webp / avifenc settings it reproduces, and the AVIF presets.
---

# Formats and encoders

image/next bundles libwebp 1.6.0, libavif 1.4.1 and aom 3.13.2, built from pinned sources. Input images
are decoded in memory-safe Rust (zune-jpeg, png, gif); the C encoders only receive decoded pixels.

## Inputs and outputs

| Input | WebP | AVIF |
|---|---|---|
| JPEG (baseline, progressive, gray, CMYK / YCCK) | lossy | ✓ |
| PNG (1-16 bit, gray, palette, alpha, Adam7) | lossless, or lossy with `lossless_png = false` | ✓ (16-bit becomes 12-bit AVIF) |
| GIF (still or animated) | lossless, animated | unsupported (served as is) |
| APNG | unsupported | unsupported |

## Equivalent command lines

The settings are those of the reference tools, using the use cases proven in modernimage-lite:

| Setting | Equivalent |
|---|---|
| WebP, JPEG | `cwebp -q <quality> -metadata icc -mt` |
| WebP, PNG (the default) | `cwebp -lossless -metadata icc -mt` |
| WebP, PNG with `lossless_png = false` | `cwebp -q <quality> -metadata icc -mt` |
| WebP, GIF | `gif2webp -mt` |
| AVIF `balanced` | `avifenc -q Q -s 6 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| AVIF `compact` | `avifenc -q Q -s 0 -d 10 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| AVIF `fast` | `avifenc -q Q -s 9 --yuv 420 --cicp 1/13/6 --autotiling -a tune=ssimulacra2` |

The output is close to those tools, not byte-identical, because the JPEG decoder differs. See
[Quality and equivalence](./quality).

## AVIF presets

| Preset | Speed | Chroma | Bit depth | When |
|---|---|---|---|---|
| `balanced` | 6 | 4:4:4 | source (8, or 12 for 16-bit PNG) | the default |
| `compact` | 0 (slowest) | 4:4:4 | 10 | maximum savings, offline conversion |
| `fast` | 9 | 4:2:0 | source | weak servers, large backlogs |

The three presets follow the templates in [AVIFで画像圧縮するときの最良設定テンプレ](https://qiita.com/fukushima1981/items/fc714da2784c30ecc2e0) (Yoshihiro
Fukushima, Qiita, 2025-12-19): `balanced` is its balanced template (バランス型), `compact` its maximum compression
(最大圧縮型) and `fast` its fastest (最速圧縮型), at the quality you set instead of its `-q 80`.

| Article | image/next |
|---|---|
| `--nclx 1/1/1`, `-a tune=11` | `--cicp 1/1/1`, `-a tune=ssimulacra2`: the same settings under libavif 1.4's names |
| `-j 16` | `avif` → `threads` (`0` = 16 for `balanced` and `fast`, the CPU count for `compact`) |
| maximum compression without `--autotiling` | `compact` adds `--autotiling`, so a large image is split into tiles that can be encoded in parallel |
| fastest with `--tilerowslog2 6 --tilecolslog2 6` | `fast` uses `--autotiling`: up to 64 × 64 tiles make files larger without saving time, and aom crashes above 512 tiles |
| fastest without a color option | `--cicp 1/13/6`, what avifenc chooses when none is given |

## Metadata

ICC profiles are kept (or converted, see [Color and orientation](./color)). EXIF and XMP are dropped,
which also removes GPS positions from published images.
