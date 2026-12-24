---
title: Conversion policies
description: Choosing webp, avif or smallest, and how quality and min_saving decide which variant is served.
---

# Conversion policies

`policy` decides which formats are produced.

| Policy | Produces | GIF | Encoding speed | Typical size |
|---|---|---|---|---|
| `webp` (default) | WebP | converted (animated WebP) | fast | 25-35 % smaller than JPEG |
| `avif` | AVIF | served as is | slow | 40-50 % smaller than JPEG |
| `smallest` | WebP, and AVIF where smaller | WebP only | slowest (both encoders) | the smaller of the two for AVIF browsers |

Browsers that accept AVIF also accept WebP, so `webp` reaches almost every visitor with the cheapest
conversion. Choose `avif` when bytes matter more than conversion time, and `smallest` when the server
can afford both encoders.

::: warning Small servers
AVIF encoding uses much more CPU and memory than WebP: converting one 49-megapixel photo took about 1 GB with
AVIF and about 240 MB with WebP in our measurement, and `jobs` conversions run at once. On shared hosting or a
small VPS, keep `webp` and `jobs = 1`. Enable `avif` or `smallest` only on a server with memory to spare; how
large the site's images are, and so how much memory a conversion takes, is up to the site.
:::

## Adoption: only lighter files

A variant is kept only if it is at least `min_saving` smaller than the original:

```toml
min_saving = 0.05   # 5 %
```

Already well-compressed JPEGs or tiny PNGs often do not shrink enough. They are recorded as
**rejected** and the original is served, without `Vary: Accept`.

## `smallest`

Both formats are encoded. **The WebP is always kept** (when it is `min_saving` smaller than the original), and
**the AVIF only when it is smaller than the WebP**. Otherwise the AVIF gets an empty mark (`a.jpg.avif.none`),
like a rejected variant, and is logged as `rejected` with `reason` "larger than the webp". When both are the same
size, only the WebP is kept. AVIF is not always the answer: for some images, small flat graphics in particular,
WebP is smaller.

So a browser that accepts AVIF gets the smaller of the two, and a browser that accepts only WebP still gets the
WebP. Every form serves the same file: configuration-only rules (`gen nginx`, `gen htaccess`, `gen iis`, the PHP
form's `.htaccess` with `'serve' => 'direct'`) choose by file existence and cannot compare sizes, but they try AVIF
first, and an AVIF exists only where it is the smaller one. In those rules "AVIF if present" means "AVIF when it is
smaller".

## Quality

```toml
[webp]
quality = 80          # cwebp -q, JPEG (and PNG with lossless_png = false)
lossless_png = true   # PNG exact; false: lossy, smaller for photo-like PNGs

[avif]
preset = "balanced"   # balanced | compact | fast
quality = 60          # avifenc -q
```

These snippets are TOML (the batch and the web server); the Apache and nginx modules and PHP write the same
settings in their own syntax ([Configuration](../reference/configuration#how-each-form-writes-a-setting)).
Settings follow `cwebp` and `avifenc`; see [Formats and encoders](../conversion/). GIF always becomes
lossless WebP, like `gif2webp`.

## Changing the policy

With the batch, changing conversion settings does not convert existing variants again. `imagenext-batch check` reports
that the cache was built with other settings; run `imagenext-batch reset` and then
`imagenext-batch run`. Watch, PHP, the modules and the web server rebuild the cache by themselves. See [Upgrades and resets](../operations/upgrades).
