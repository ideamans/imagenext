---
title: Quality and equivalence
description: How close image/next's output is to cwebp, gif2webp and avifenc, measured with SSIMULACRA2 and file size.
---

# Quality and equivalence

image/next is tested against the reference encoders on every change: every fixture is encoded by both,
and the perceptual quality against the source (SSIMULACRA2, higher is better) and the file size are
compared.

Measured 2026-11-28:

| Comparison | Cases | Mean score difference | Total size ratio |
|---|---|---|---|
| WebP lossy vs `cwebp` 1.6.0 (q50 / 80 / 95) | 72 | +0.018 | 1.0025 |
| WebP lossless vs `cwebp -lossless` | 24 | pixels identical to the source | 0.9995 |
| AVIF vs modernimage-lite (3 presets, q80) | 64 | -0.020 | 1.0003 |
| GIF vs `gif2webp` 1.6.0 | 10 | frames identical | 1.000 |

PNG input produces byte-identical WebP and AVIF; JPEG input differs slightly because the JPEG decoder
differs (at most 3 levels per channel against libjpeg).

## Acceptance criteria

Per case at most 3.5 points lower and 10 % larger than the reference; over the corpus a mean score
difference of at least -0.3 and a total size ratio of at most 1.01.

## Known differences

- 4:2:0 JPEG with the AVIF `fast` preset: avifenc copies the JPEG's YUV planes; image/next converts from
  RGB. Small, sharp images can score up to about 3 points lower.
- EXIF orientation: image/next rotates the pixels; avifenc writes `irot` / `imir`, cwebp ignores it.
- XMP: gif2webp keeps it by default; image/next never writes it.

## Choosing a quality

The defaults (WebP 80, AVIF 60) give visually transparent results for photos at a fraction of the size.
PNG is encoded losslessly by default: screenshots, diagrams and text keep every pixel. A PNG that holds a photo can
come out larger than the original losslessly and then stays as it is (`min_saving`); `lossless_png = false` encodes
PNG lossy with `quality` instead.
