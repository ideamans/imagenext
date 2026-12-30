---
title: What is image/next?
description: "Next-generation images for every small site. image/next is an open-source project: six products, one for each kind of web server, that serve your images as WebP and AVIF."
---

# What is image/next?

**Next-generation images for every small site.**

image/next is an open-source project that brings small web servers and shared hosting to serving images in
next-generation formats. It comes as six products, each fitted to a kind of web server: install the one that fits,
and your images are served as WebP and AVIF, far lighter than the formats they replace.

image/next makes any website serve **WebP and AVIF** instead of JPEG, PNG and GIF, without
changing the HTML and without changing image URLs.

```text
GET /img/photo.jpg            Accept: image/avif,image/webp,*/*
→ 200  Content-Type: image/webp   Vary: Accept   (28 KB instead of 175 KB)

GET /img/photo.jpg            Accept: image/png,*/*      (an old browser)
→ 200  Content-Type: image/jpeg   Vary: Accept   (the original)
```

The same URL returns the lightest format each browser accepts. Pages, CMSs and templates stay as
they are.

## One core, many forms

Sites are hosted in very different ways: a VPS with nginx, a shared hosting account that only
allows `.htaccess` and PHP, Windows with IIS, a CDN in front of an origin. image/next ships the same
conversion core in a form for each of them:

| Form | For |
|---|---|
| [Batch](../batch/) | `imagenext-batch` run by cron or deploys + the same branching by your web server, also on shared hosting |
| [PHP](../php/) | `imagenext-php` for shared hosting with `.htaccess` and PHP |
| [Watch](../watch/) | `imagenext-watch`, a service that converts as images change + branching by your web server (Apache, nginx, IIS) |
| [Apache module](../apache-module/) | `mod_imagenext`, installed with `dnf` / `apt` |
| [nginx module](../nginx-module/) | `ngx_imagenext`, installed with `dnf` / `apt` |
| [Web server](../server/) | `imagenext-server` behind your web server, or between a CDN and an origin |

All forms understand the same [settings](../reference/configuration), each written the way its host is configured,
and share the same [cache layout](../reference/cache-layout), so you can move from one form to another without
converting again.
Each form has its own documentation, from overview to operations; start at [Choosing a form](./choose-a-form).

## What it promises

- **The image looks the same.** Orientation, color profiles (including CMYK and wide gamut) and
  transparency are handled so the WebP / AVIF looks like the original does in a browser. Inputs that
  cannot be converted faithfully are not converted. See [Input variations](../conversion/variations).
- **Only lighter files are served.** A variant is used only if it is at least 5 % smaller than the
  original (configurable). Otherwise the original is served.
- **A changed original is never answered with an old variant.** Freshness is checked on every request
  (PHP and the forms with a module or daemon), seconds after a change (watch) or on every batch run (batch).
- **Untrusted images are decoded in memory-safe Rust.** The C encoders (libwebp, libavif, aom) only
  ever see decoded pixels.

## What it is not

- **Not for distributed systems.** image/next targets one server with a local file system. A cache
  shared by several servers over NFS / SMB / EFS is not supported.
- **Not for large servers, nor for sites where anyone can upload images.** Conversion uses the memory and CPU of the
  server that serves the site, and an uploaded image can be made to use a lot of both. See
  [Security notes](../operations/security-notes).
- **Not an image resizing service.** It converts formats; it does not resize or crop.
- **Not for CDNs that ignore `Vary`.** See [CDNs and Vary](./cdn).

image/next is open source under the [MIT License](../project/license).
