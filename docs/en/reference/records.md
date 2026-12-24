---
title: Records and outcomes
description: What image/next records for every original, the four outcomes, and the notes it keeps about color and metadata.
---

# Records and outcomes

The outcome of every format is always kept as a file: the variant, or an empty mark (`photo.jpg.avif.none`), both
with the original's modification time. Where the record database is used, the worker also records the
original's fingerprint, the outcome per format and notes ([files first, records on top](../guide/how-it-works#freshness)):

```json
{
  "source": { "size": 175094, "mtime": 1764300000, "inode": 9123345, "device": 64769 },
  "webp": { "result": "adopted", "size": 28802 },
  "avif": { "result": "unsupported", "reason": "GIF cannot be converted to AVIF" },
  "converted_at": 1764300123,
  "notes": ["ExifDropped", "IccKept", "OrientationApplied(6)"],
  "digest": "5f0c…e81a"
}
```

## Deploys that rewrite every file {#deploys}

A deploy from a checkout (CI, `git clone`) gives every file the time of the checkout, and `rsync -a` or a copy
writes each one again, even when its contents did not change. The original then has another modification time
(and inode), which would make every variant stale and convert the whole site again after each deploy.

With records, the worker keeps `digest`, the SHA-256 of the conversion settings and the original it converted.
When an original comes back with the same size and the same digest, its variants and marks only take the new
time and the record follows (`convert.unchanged` in the debug log); nothing is converted. Hashing reads the file
once: about 2 seconds for 7,800 images (520 MB) on a small server, against hours of conversion. Originals whose
contents changed, records written before `digest` existed, and sites with `records = "off"` are converted as before.

The forms that convert on request (the Apache and nginx modules, PHP) notice a deploy on the first request for a
rewritten image: that request gets the original, and the converter started after the response re-stamps that image
and then **every other original a deploy rewrote**, in one pass (`restamp.sweep` in the log, under
`<state_dir>/restamp.lock`). Re-stamping takes no conversion slot, so the images of a page that arrive together do
not wait for one another, and a few seconds after the first request the whole site is served as before. Originals
whose contents changed are converted on their own requests, as usual. `imagenext-batch run` and `imagenext-watch`
go through every original themselves; the web server in local mode re-stamps each image on its own request.

## Outcomes

| Outcome | On disk | Served |
|---|---|---|
| `adopted` | the variant | the variant, to clients that accept it |
| `rejected` | a mark | the original (the variant was not `min_saving` smaller) |
| `unsupported` | a mark | the original (GIF to AVIF, HDR PNG, 4:1:1 JPEG, ...) |
| `failed` | a mark | the original (corrupt, too large, unreadable) |

None of them is retried until the original changes, or after a reset. Without records, the reason (`reason`)
and the notes are not kept; only the outcome is.

## Notes

| Note | |
|---|---|
| `OrientationApplied(n)` | The EXIF orientation was applied to the pixels. |
| `ExifDropped`, `XmpDropped` | Metadata was not carried over. |
| `IccKept` | An RGB ICC profile is embedded in the variant. |
| `IccConvertedToSrgb(space)` | Pixels were converted to sRGB with the RGB / gray / CMYK profile. |
| `IccDropped(reason)` | The profile did not match the pixels or was invalid (browsers ignore it too). |
| `CmykWithoutProfile` | A CMYK JPEG without profile was converted with the naive formula, like browsers. |
| `PngColorChunksApplied` | PNG `gAMA` + `cHRM` were applied, like Chrome. |
| `PngGammaIgnored(g)` | PNG `gAMA` without `cHRM` was not applied, like Chrome. |
| `CicpToIcc` | A PNG `cICP` chunk became an embedded ICC profile. |
| `GainMapDropped` | An HDR gain map was dropped; the SDR image was converted. |
| `DepthReduced` | 16-bit samples were reduced to 8 bits (WebP). |

## Inspecting

```sh
imagenext-batch status
imagenext-batch explain /img/photo.jpg --accept 'image/avif,image/webp'
```
