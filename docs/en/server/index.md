---
title: "imagenext-server"
description: "A daemon that serves originals and variants and converts on the first request: behind your web server for a local document root, or between a CDN and an origin."
---

# imagenext-server

`imagenext-server` is a small daemon that runs behind your web server (nginx, Apache). The web server forwards only
image requests to it, and `imagenext-server` answers with the WebP or the JPEG version to suit the browser. An image without a
WebP version yet is converted right after the first request has been answered. No cron job is needed.

AVIF versions work the same way ([Conversion policies](../guide/policies)). This manual calls WebP and AVIF versions
**variants**, and the images you uploaded **originals**. It runs in one of two modes:

| Mode | Originals come from | Put it |
|---|---|---|
| **local** | a document root on the same machine | behind nginx or Apache |
| **proxy** | an origin you cannot change, over HTTP | between a CDN and the origin |

It always runs **behind** something that keeps TLS, HTTP/2 and HTTP/3: your web server or the CDN.

## How it fits together

### Local mode

![Local mode](/figures/en/server/1-01.webp)

1. The browser requests an image.
2. The web server forwards only image requests to `imagenext-server`. HTML and everything else are served by the web server as before.
3. On every request `imagenext-server` compares the original with its WebP version and reads the WebP version if it is current.
4. It returns the WebP or the JPEG through the web server.
5. If there is no WebP version, or it is older than the original, its built-in workers convert the image after the response. No cron is needed.

### Proxy mode

![Proxy mode](/figures/en/server/2-01.webp)

1. The browser requests an image.
2. Requests for images the CDN has not cached reach `imagenext-server`.
3. `imagenext-server` fetches the original from the origin and, after a while, checks it for changes. The origin is not changed.
4. It keeps a copy of the original in its local cache and converts it to WebP.
5. It returns the WebP or the JPEG; the CDN caches them separately per `Accept`.

*Thick blue borders: image/next; the rest is what you already have.*

<a href="/animations/en/server.html" target="_blank" rel="noopener">Watch the animation</a> · <small>Icons: <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a> (CC BY 4.0)</small>

## Advantages and drawbacks

**Advantages**

- Sits behind your web server or CDN with few changes to them
- Checks the original on every request, so a replaced original never gets its old variant
- In proxy mode it also handles originals on another server

**Drawbacks**

- Needs a place to run a daemon (a VPS, a dedicated server, a container)
- Image requests pass through one more hop
- One more process to monitor and restart

## When to use it

- You can run a daemon, but cannot (or do not want to) install a web server module.
- You want freshness on every request and conversion on the first request.
- Proxy mode: the site's servers cannot be changed (a SaaS platform, a managed CMS) but you control the CDN.

Not for several servers sharing a cache: image/next targets one server.

## Requirements

| | |
|---|---|
| `imagenext-server` | Linux, FreeBSD, Windows; macOS (arm64) for testing, in the foreground |
| In front | nginx, Apache, or a CDN that varies on `Accept` ([CDNs and Vary](../guide/cdn)) |

## Install

After adding the pkg.imagenext.net repository once ([Installation](../guide/install)):

```sh
sudo apt install imagenext-server    # Debian / Ubuntu
sudo dnf install imagenext-server    # RHEL-compatible
pkg install imagenext-server         # FreeBSD
```

Windows uses the install script. Putting it behind nginx or Apache: [Getting started](./get-started).

## The flow in detail

The daemon checks the original against its variant (or record) on every request and converts in the background.

```d2 The imagenext-server flow: first request, built-in worker, next request
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "Browser"
w: "Web server\nor CDN"
s: "imagenext-server" {class: inx}
d: "Disk\n(originals, variants,\nrecords)"

"1. The first request": {
  b -> w: "GET /img/a.jpg"
  w -> s: "forward"
  s -> d: "stat the original,\ncompare the variant\n(or its record)"
  d -> s: "no variant"
  s -> w: "200 JPEG, Vary: Accept"
  w -> b: "200 JPEG"
}
"2. After the response: built-in worker": {
  s -> d: "read the original"
  s -> s: "convert"
  s -> d: "write a.jpg.webp\n(the original's time)"
}
"3. The next request": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> s: "forward"
  s -> d: "stat the original,\ncompare the variant\n(or its record)"
  d -> s: "matches"
  s -> w: "200 WebP"
  w -> b: "200 WebP"
}
```

*Thick borders: image/next. The rest is what you already have.* *Click a diagram to open it at full size.*

## Processing details

For each image request the daemon decides (see [HTTP responses](../reference/http)): the variant, or
the original; in that case its built-in worker converts the image once the response is
sent (`jobs` at a time). It answers `GET` and `HEAD` with `ETag`, `Last-Modified`, `304` and `Range`.

Next: [Getting started](./get-started) (local mode) or [Proxy mode](./proxy).
