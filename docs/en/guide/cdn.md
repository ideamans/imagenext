---
title: CDNs and Vary
description: Serving WebP and AVIF under the same URL requires caches to vary on the Accept header. Which CDNs work and how to configure them.
---

# CDNs and Vary

The same URL returns WebP to one browser and JPEG to another. Every cache between the server and the
browser must therefore keep them apart, keyed on the `Accept` request header. image/next sends
`Vary: Accept` on every response that can differ.

- **Browsers** honor `Vary`.
- **A CDN must honor `Vary: Accept`**, or be configured to include `Accept` in its cache key.
  Otherwise the first response is cached and sent to everyone, and old browsers may receive AVIF.

::: danger Not supported
CDNs that can neither honor `Vary: Accept` nor key on `Accept` are not supported. Use a plan or a CDN
that can, or put the CDN in front of [imagenext-server in proxy mode](../server/proxy) only for images that do not
vary.
:::

## Cloudflare

- **Pro and above:** enable *Vary for Images*.
- **Free:** *Vary for Images* is not available. Create a Cache Rule that includes the `Accept` header
  in the cache key for image paths (Vary in Cache Rules is available on all plans since July 2026).

## Amazon CloudFront

Raw `Accept` values vary a lot between browsers, which splits the cache. Normalize it at the edge
(a CloudFront Function that rewrites `Accept` to `image/avif,image/webp`, `image/webp` or empty) and add
the header to the cache policy.

## Others

Fastly, Akamai and most CDNs with configurable cache keys can do the same: key on a normalized
`Accept` for `*.jpg`, `*.jpeg`, `*.png` and `*.gif`.

## Without a CDN

Nothing to configure. Browsers and image/next handle `Vary: Accept` themselves.
