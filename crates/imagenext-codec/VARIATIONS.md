# Input variations

How imagenext-codec handles each kind of input, and why. The rule behind every row:
**the WebP / AVIF must look like the original does in a browser.** When that cannot be
guaranteed, the conversion is refused (`Err`) and the original is served instead.

Every row is covered by a test (`tests/variations.rs`, `tests/equivalence.rs`). Color rows are
checked against ImageMagick/lcms2 rendering both the input and our output to sRGB, together with a
negative control (the same input with its profile ignored) to show the check would catch a mistake.

Measured 2026-11-28 (lossless WebP output, mean / max absolute difference in 8-bit levels).

## Orientation

| Input | Handling | Result |
|---|---|---|
| JPEG EXIF Orientation 2-8 (little- and big-endian TIFF) | Applied to the pixels, EXIF dropped | matches `magick -auto-orient`: mean 0.01 |
| JPEG EXIF orientation + ICC profile | Both: rotated pixels, profile kept | mean 0.01 |
| PNG `eXIf` before `IDAT` | Applied, like Safari and Chromium (2024+) | pixel-exact rotation |
| PNG `eXIf` after `IDAT` | Ignored (browsers require it before the image data) | - |

Rotating the pixels (rather than writing EXIF / `irot` into the output) gives the same result in
every browser. A page that sets `image-orientation: none` would see the rotated image; this is rare
enough to accept.

## Color

| Input | Handling | Result | Profile ignored would be |
|---|---|---|---|
| RGB ICC (sRGB, Display P3, ...) | Kept in the output (default `IccPolicy::Keep`) | mean 0.01 | mean 3.70 (P3) |
| RGB ICC with `IccPolicy::ConvertToSrgb` | Pixels converted to sRGB, no profile | mean 0.02 | |
| ICC larger than 64 KB (several JPEG APP2 segments) | Reassembled, kept byte for byte | mean 0.01 | |
| Grayscale image + gray ICC | Converted to sRGB (WebP has no gray mode) | mean 0.01 | mean 11.37 |
| CMYK JPEG (Adobe, inverted) + CMYK ICC | Converted to sRGB with the profile | mean 0.24 | mean 18.72 |
| YCCK JPEG (Adobe) + CMYK ICC | Converted to sRGB with the profile | mean 0.27 | mean 18.68 |
| CMYK / YCCK JPEG without ICC | Naive conversion, as browsers do | mean 0.00 | |
| Profile that is not an ICC profile | Dropped (browsers ignore it) | mean 0.01 | |
| Profile for another color space (gray ICC on RGB, RGB ICC on gray, CMYK ICC on RGB) | Dropped | mean 0.00-0.01 | |
| 16-bit PNG + ICC | Converted in 16 bits | mean 0.08 | |
| PNG `cICP` 1/13 (sRGB) | Nothing to do | exact | |
| PNG `cICP`, other SDR (e.g. 12/13 Display P3) | Turned into an embedded ICC profile | profile equals moxcms Display P3 | |
| PNG `cICP` PQ / HLG (HDR) | **Refused** | - | |
| PNG `gAMA` + `cHRM` (no iCCP / sRGB / cICP) | Applied to the pixels, as Chrome does | within 1 level of the formula | |
| PNG `gAMA` alone | Not applied, as Chrome does (Firefox applies it) | exact | |
| PNG `sRGB` chunk | Wins over gAMA / cHRM | exact | |
| AVIF output with a profile | Profile carried in AVIF too | mean 0.12-0.41 (lossy) | |

Precedence in PNG follows the Third Edition: cICP > iCCP > sRGB > gAMA/cHRM.

CMYK and grayscale profiles are never copied into the output: WebP and AVIF are RGB, and a CMYK
profile on RGB data is invalid. Profiles are parsed by moxcms (pure Rust); no C code reads them.

## JPEG structure

| Input | Handling | Result vs libjpeg |
|---|---|---|
| Chroma sampling 4:4:4, 4:2:2, 4:2:0, 4:4:0 | Converted | mean 0.01-0.29 |
| Chroma sampling with a factor of 4 (4:1:1, 4:1:0) | **Refused**: zune-jpeg 0.5 decodes them to wrong colors | - |
| Progressive, restart intervals, bytes after EOI | Converted | mean <= 0.29 |
| Grayscale | Converted | mean 0.00 |
| RGB JPEG (`cjpeg -rgb`, no YCbCr) | Converted | mean 0.01 |
| Arithmetic coding, 12-bit precision, lossless JPEG | **Refused** (not supported by zune-jpeg) | - |
| Ultra HDR / ISO 21496-1 gain map | Gain map dropped, SDR base image converted, `Note::GainMapDropped` | - |
| EXIF, XMP | Dropped (`Note::ExifDropped`, `Note::XmpDropped`) | - |

## PNG layout

| Input | Result vs ImageMagick decode |
|---|---|
| Gray 1, 2, 4, 8, 16 bits; gray + tRNS | exact |
| Gray + alpha 8, 16 bits | exact |
| RGB 8, 16 bits; RGB + tRNS | exact |
| RGBA 8, 16 bits; fully transparent | exact |
| Palette 4, 8 bits; palette + tRNS | exact |
| Interlaced (Adam7) | exact |
| Animated PNG (APNG) | **Refused** (converting the first frame would drop the animation) |

16-bit samples go to WebP as their high byte (like libpng's `strip_16`, what cwebp reads) and to
AVIF as 16-bit input encoded at 12 bits (what avifenc does).

## GIF

| Input | Handling |
|---|---|
| Still, animated, interlaced, local color tables, transparency, disposal (none / background / previous), loop counts, zero delays | Converted to WebP; frames, timings and loop count identical to `gif2webp` |
| GIF to AVIF | **Refused** (AVIF output is still images only) |
| XMP / ICC application extensions | XMP dropped; ICC kept |

## Notes for the caller

Every conversion returns `Output { data, notes }`. The notes say what was applied, converted or
dropped, so a server can log it; `GainMapDropped` lets a caller choose to keep HDR originals.
