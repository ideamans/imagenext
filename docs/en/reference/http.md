---
title: HTTP responses
description: Status codes and headers image/next sends for originals and variants, and how the Accept header is read.
---

# HTTP responses

## How `Accept` is read

Only explicit `image/avif` and `image/webp` entries count (`q=0` means refused). Wildcards
(`image/*`, `*/*`) do not: browsers that cannot decode AVIF send them too.

| `Accept` | Accepts |
|---|---|
| `image/avif,image/webp,image/apng,*/*;q=0.8` (Chrome) | AVIF, WebP |
| `image/webp,*/*` | WebP |
| `image/png,image/*;q=0.8,*/*;q=0.5` | neither |

The query string is ignored for local originals: `/a.jpg?v=3` is `/a.jpg`.

## Decisions and responses

| Decision | Status | Body | Headers |
|---|---|---|---|
| variant | 200 / 206 / 304 | the variant | `Content-Type: image/webp` or `image/avif`, `Vary: Accept` |
| original, may vary | 200 / 206 / 304 | the original | `Vary: Accept` |
| original, will not vary | 200 / 206 / 304 | the original | (no `Vary`) |
| pass | as usual | as usual | as usual |
| not found | 404 | | |
| bad path | 400 | | |

"Will not vary" means every format the policy wants was rejected or is unsupported for this image (a
tiny PNG, a GIF under `avif`), so no client can get a variant.

A **bad path** contains `..`, an encoded `/` or `\`, NUL or other control characters, or characters
Windows does not allow in file names (`: * ? " < > |`).

## Caching headers

| Form | `ETag` / `Last-Modified` / `Range` | `Cache-Control` |
|---|---|---|
| Configuration only | your web server's (from the file served) | your web server's |
| imagenext-server, PHP, modules | from the file served | none by default; short or long cache when set, below |

The variant and the original are different files, so their `ETag`s differ.

By default no `Cache-Control` is sent, as a plain web server serving files would. A small server sees every
request anyway. When a CDN or a caching proxy (nginx `proxy_cache`, Varnish) sits in front, set both durations,
`short_cache` and `long_cache` ([Caching headers](./configuration#caching-headers)); `Cache-Control: public, max-age=<n>` then takes one of them:

| Response | Duration |
|---|---|
| an original served while its variant is being made | **short cache**, `short_cache` (`"5s"` is a good start) |
| a variant | **long cache**, `long_cache` (`"1d"` is a good start) |
| a variant served while another format is being made, or while the cache is rebuilt after a settings change ([The serve decision](../guide/how-it-works#the-serve-decision)) | short cache |
| an original the client keeps (it accepts no variant format, or the image is not converted) | long cache |

The short cache is what makes "serve the original now, convert after the response" work behind a CDN: the
original is dropped within seconds, and the next request gets the variant. Set both: a CDN given no header
applies its own default TTL, which may keep the original for hours.

A CDN must also split its cache by `Accept` (honor `Vary: Accept`), or browsers that cannot decode a format
receive it. Choose a CDN that does.

## Debug header

With `debug_header` set: `debug_header = true` in `server.toml`, `ImageNextDebugHeader On` (Apache module) or
`debug_header on;` inside `imagenext { }` (nginx module):

```text
X-Imagenext: variant=webp
X-Imagenext: original; reason=not-converted-yet; converting
X-Imagenext: original; reason=rejected
```

Do not enable it in production behind a shared cache: it does not vary.
