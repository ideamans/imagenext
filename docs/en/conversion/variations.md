---
title: Input variations
description: How image/next handles each kind of input JPEG, PNG and GIF, measured against ImageMagick and the reference encoders.
---

# Input variations

The rule behind every row: **the WebP / AVIF must look like the original does in a browser.** When that
cannot be guaranteed, the conversion is refused and the original is served.

Each row is covered by an automated test. Color rows are checked against ImageMagick / lcms2 rendering
both the input and the output to sRGB, with a negative control (the profile ignored) to prove the check
would catch a mistake. Values are mean / max absolute differences in 8-bit levels.

## Orientation

| Input | Handling | Result |
|---|---|---|
| JPEG EXIF orientation 2-8 | applied to the pixels, EXIF dropped | mean 0.01 vs `magick -auto-orient` |
| JPEG orientation + ICC profile | both: rotated, profile kept | mean 0.01 |
| PNG `eXIf` before `IDAT` | applied, as Safari and Chromium do | pixel-exact |
| PNG `eXIf` after `IDAT` | ignored (browsers require it before the image data) | |

## Color

| Input | Handling | Result | Profile ignored |
|---|---|---|---|
| RGB ICC (sRGB, Display P3, ...) | kept in the output | mean 0.01 | mean 3.70 (P3) |
| RGB ICC, `icc = "convert-to-srgb"` | converted to sRGB, no profile | mean 0.02 | |
| ICC over 64 KB (several APP2 segments) | reassembled and kept byte for byte | mean 0.01 | |
| Gray image + gray ICC | converted to sRGB | mean 0.01 | mean 11.37 |
| CMYK JPEG + CMYK ICC | converted to sRGB | mean 0.24 | mean 18.72 |
| YCCK JPEG + CMYK ICC | converted to sRGB | mean 0.27 | mean 18.68 |
| CMYK / YCCK JPEG, no ICC | naive conversion, as browsers do | mean 0.00 | |
| Invalid or mismatched profile | dropped (browsers ignore it) | mean 0.00-0.01 | |
| PNG `cICP` sRGB | nothing to do | exact | |
| PNG `cICP` other SDR (e.g. Display P3) | becomes an embedded ICC profile | | |
| PNG `cICP` PQ / HLG (HDR) | **refused** | | |
| PNG `gAMA` + `cHRM` | applied to the pixels, as Chrome | within 1 level | |
| PNG `gAMA` alone | not applied, as Chrome (Firefox applies it) | exact | |

## JPEG structure

| Input | Handling |
|---|---|
| 4:4:4, 4:2:2, 4:2:0, 4:4:0; progressive; restart intervals; bytes after EOI; gray; RGB JPEG | converted (mean <= 0.29 vs libjpeg) |
| Sampling factor 4 (4:1:1, 4:1:0) | **refused**: the Rust decoder would produce wrong colors |
| Arithmetic coding, 12-bit, lossless JPEG | **refused** |
| Ultra HDR / ISO 21496-1 gain map | gain map dropped, SDR image converted, noted |

## PNG layouts

Gray 1, 2, 4, 8, 16 bit, gray + tRNS, gray + alpha 8 / 16, RGB 8 / 16, RGB + tRNS, RGBA 8 / 16, fully
transparent, palette 4 / 8, palette + tRNS and Adam7 are decoded exactly (lossless WebP equals
ImageMagick's decode). Animated PNG is **refused**.

## GIF

Still, animated, interlaced, local color tables, transparency, disposal (none / background / previous),
loop counts and zero delays: frames, timings and loop count are identical to `gif2webp`.
