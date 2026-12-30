---
title: "Proxy mode"
description: "Run imagenext-server between a CDN and an origin you cannot change: it fetches originals, converts them and serves variants."
---

# Proxy mode

In proxy mode, imagenext-server fetches originals from an origin over HTTP instead of reading a local
document root. Put it between the CDN and the origin, for image paths.

## How it works

1. On the first request for an image, the proxy fetches it from the origin and stores it under
   `root` (by default `/var/lib/imagenext/<origin host>/originals`). From then on the copy is converted and served as in the local mode.
2. For `revalidate` after it was fetched (default `"1h"`), a copy is fresh: the origin is not asked.
3. A request for a stale copy is **revalidated with the origin before responding** (`If-None-Match` /
   `If-Modified-Since`), just as the local mode checks the original before responding.
4. The answer decides the response; a stale copy, or a variant made from it, is never served:
   - `304` (unchanged): the copy is fresh for another `revalidate`, and the variant is served as usual.
   - changed: as on the first request, the new original is served and converted after the
     response.
   - `404`: the copy and its variants are removed, and `404` is returned.
   - `401`, `403`, `410` (the origin now protects or has withdrawn it): the copy and its variants are removed, and the
     origin's response is returned. A copy is never served past a refusal.
5. Query strings are part of the identity (the origin may vary on them).
6. Origin errors, and images it does not convert (`exclude`, outside `min_size` / `max_size`), are passed through
   unchanged. Requests for anything that is not an image (no extension in `extensions`) get `404` and never reach the
   origin: send only image paths to the proxy (the CDN sends the rest to the origin). An origin often trusts its
   proxies more than the internet, so relaying every path would open it to anyone.
7. Only images are relayed. A `200` whose `Content-Type` is not `image/*` (a page under an image's name) is an origin error (`502`, or
   the copy if there is one). Without a type, or with `application/octet-stream`, the first bytes must be an image's.
   A path below another image (`/a.png/x.png`) is passed through, never stored or converted.

Next: [Getting started](./get-started).

## 1. Install

```sh
sudo apt install imagenext-server    # or: sudo dnf install imagenext-server
```

Add the pkg.imagenext.net repository first ([Installation](../guide/install)). The package installs the
`imagenext-server` service, disabled, run as the web server's user; it does not start the service. Without a package
(an archive, or Windows), [register the service](./operations#running-as-a-service) yourself.

## 2. Configure

`/etc/imagenext/server.toml`:

```toml
listen = "0.0.0.0:8090"
origin = "https://origin.example.com"   # this switches to proxy mode
```

Fetched originals, variants and state go to `/var/lib/imagenext/origin.example.com/{originals,cache,state}`
by default ([Directories](./configuration#directories)); set `root`, `cache_dir` or `state_dir` to put them elsewhere.

```sh
sudo systemctl enable --now imagenext-server
sudo systemctl restart imagenext-server   # if it was already running (in local mode): it reads server.toml only at start
```

Put TLS in front of it (a reverse proxy, or the CDN connecting over a private network) if the CDN reaches
it over the internet.

## 3. Route the CDN

Add an origin for image paths (`*.jpg`, `*.jpeg`, `*.png`, `*.gif`) pointing at the proxy, and include the
`Accept` header in the cache key. See [CDNs and Vary](../guide/cdn).

## 4. Verify

```sh
curl -sI -H 'Accept: image/webp' http://proxy-host:8090/img/photo.jpg
```

The first request fetches and returns the original; a request a moment later returns WebP.

## Query strings

Unlike the local forms, a query is part of the original's identity. It is mapped to a cache path as
`<path>{q}/<first 12 characters>__<sha1 of the query>`, so `/a.jpg?w=300` and `/a.jpg?w=600` are two
originals. See [Cache layout](../reference/cache-layout). A path whose decoded form contains `{q}` is refused
with `400`.

::: warning
Each distinct query stores one more copy and starts one more conversion, and most origins ignore unknown parameters:
anyone can make the proxy store `/a.jpg?1`, `/a.jpg?2`, … Watch the disk (below), and put the proxy behind a CDN or
web server that strips queries your site does not use.
:::

## Requests to the origin

The proxy sends `GET` with `Host: origin_host`, without the browser's cookies or authorization headers.
Redirects are passed through and not stored. For an image it asks for the canonical form of the path the copy is
kept under (`/img/%61.jpg` and `/img//a.jpg` ask for `/img/a.jpg`), so a request spelled differently cannot store
other bytes under another URL's copy. An image the origin marks `Cache-Control: private` or `no-store` (a
captcha, a picture for one visitor) is passed through and never copied, converted or served to anyone else.
Every response of the server says `X-Content-Type-Options: nosniff`.

## When the origin fails

An error is a `200` that is not an image, a response other than `200` / `304` / `404` / `401` / `403` / `410`, a refused connection, or no answer within
`origin_timeout`.

| | The proxy has a copy | It has none |
|---|---|---|
| origin error | serves the copy (and its variant), as if the origin had answered `304` | passes the origin's response through; `502` if the origin could not be reached, `504` on timeout |
| origin answers `404` | removes the copy and its variants, returns `404` | returns `404` |
| origin answers `401`, `403` or `410` | removes the copy and its variants, passes the origin's response through | passes the origin's response through |

The error (or `404`, `401`, `403`, `410`) is remembered for `error_cache` (default `"10s"`). Meanwhile requests for that image do
not reach the origin: they get the copy, or the same status again. The next request after it asks the origin
again, so a recovered origin is picked up within seconds and a failing one is not hammered. A remembered response is
replayed without the origin's `Set-Cookie`, and at most 1,024 of them are kept (beyond that, the origin is asked).

## Disk usage

The copies of the originals and the variants stay until the origin removes the image (a revalidation
answered `404` removes both; an image nobody requests is never revalidated, so it stays). Watch the disk; `imagenext-batch status` shows the totals. Below `min_free` (default `"1GB"`) the daemon stops
converting and stores no new copies (new images pass through from the origin) ([Disk space](./operations#disk-space)).

The settings (`origin`, `origin_host`, `revalidate`) are in [Configuration](./configuration).
