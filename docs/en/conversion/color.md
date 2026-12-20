---
title: Color and orientation
description: Why image/next applies orientation to pixels, which ICC profiles it keeps or converts, and the icc setting.
---

# Color and orientation

## Orientation

Cameras store photos sideways and record the rotation in EXIF. Browsers apply it. image/next applies it
to the pixels before encoding, then drops EXIF, so the variant is upright in every browser. Rotating
decoded pixels is lossless.

PNG can carry EXIF too (`eXIf`). Safari and Chromium apply it when the chunk comes before the image
data, so image/next does the same.

## ICC profiles

| Profile in the original | Variant |
|---|---|
| RGB (sRGB, Display P3, Adobe RGB, ...) | profile kept (`icc = "keep"`), or pixels converted to sRGB (`icc = "convert-to-srgb"`) |
| gray | pixels converted to sRGB, no profile (WebP has no gray mode) |
| CMYK | pixels converted to sRGB, no profile (WebP and AVIF are RGB) |
| invalid, or for another color space than the pixels | dropped, as browsers ignore it |

### `keep` or `convert-to-srgb`?

- `keep` (default) preserves wide-gamut photos (iPhone photos are Display P3) in browsers that color-manage.
- `convert-to-srgb` makes the output identical in every browser, including ones that ignore embedded
  profiles, at the cost of clipping colors outside sRGB.

Profiles are parsed and applied by moxcms, a color management library written in Rust.

## PNG color chunks

Without an ICC profile, a PNG may describe its colors with `cICP`, `sRGB`, or `gAMA` + `cHRM`. image/next
follows the PNG Third Edition precedence (cICP > iCCP > sRGB > gAMA/cHRM) and Chrome's behavior for
`gAMA` + `cHRM`. HDR PNGs (cICP with PQ or HLG) are not converted.
