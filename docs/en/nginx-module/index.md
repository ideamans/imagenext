---
title: "nginx module"
description: "ngx_imagenext, a nginx module that decides on every request and lets nginx send the variant; the converter bundled with it converts in the background."
---

# nginx module

`ngx_imagenext` is a module you add to nginx. On every image request, nginx itself checks whether a WebP version exists
and is current, and answers with the WebP or the JPEG version. If there is no WebP version yet, the bundled converter makes it
after the response. nginx sends the files itself, so HTTP/2, TLS and cache headers work as usual. Nothing else to install, nothing
left running.

AVIF versions work the same way ([Conversion policies](../guide/policies)). This manual calls WebP and AVIF versions
**variants**, and the images you uploaded **originals**.

## How it fits together

![How the nginx module fits together](/figures/en/nginx-module/1-01.webp)

1. The browser requests an image.
2. `ngx_imagenext`, added to nginx, compares the original with its WebP version on every request and reads the WebP version if it is current.
3. nginx itself returns the WebP or the JPEG, so HTTP/2, TLS and cache headers work as usual.
4. If there is no WebP version, or it is older than the original, it starts the bundled `imagenext-convert` for that image after the response.
5. `imagenext-convert` reads the original and writes the WebP version. An outdated WebP version is never returned after the original is replaced.

*Thick blue borders: image/next; the rest is what you already have.*

<a href="/animations/en/nginx-module.html" target="_blank" rel="noopener">Watch the animation</a> · <small>Icons: <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a> (CC BY 4.0)</small>

## Advantages and drawbacks

**Advantages**

- The web server decides by itself: no extra hop, the fastest way to serve
- Checks the original on every request, so a replaced original never gets its old variant
- Nothing else to install or keep running: the converter is in the package and runs only when needed

**Drawbacks**

- Installing the package and the module needs administrator rights on the server
- The module must match the web server version
- Variants of deleted originals stay on disk (they are never served); [imagenext-batch](../batch/) removes them

## When to use it

- You administer the server and can install packages.
- You want freshness on every request, conversion on the first request, and the web server to keep
  sending files itself.

## Requirements

| | |
|---|---|
| nginx | the latest release of each supported distribution ([support policy](../project/support)) |
| Package | `nginx-module-imagenext` / `libnginx-mod-http-imagenext`, pinned to the distribution's nginx (includes the converter); FreeBSD: an archive per nginx version ([Installation](../guide/install#packages)); not for macOS or Windows |
| Permissions | the nginx user owns the cache and state directories (the master process creates them at start-up) |

## Install

After adding the pkg.imagenext.net repository once ([Installation](../guide/install)):

```sh
sudo dnf install nginx-module-imagenext        # RHEL-compatible
sudo apt install libnginx-mod-http-imagenext   # Debian / Ubuntu
```

The package loads the module; you enable it with an `imagenext { }` block in a `server`. FreeBSD uses an archive per
nginx version. Both: [Getting started](./get-started).

## The flow in detail

The module checks the original against its variant (or record) on every request. Without a variant it sends the original
and then starts the bundled converter for that image.

```d2 The module flow: first request, conversion, next request, a replaced original
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "Browser"
m: "nginx\n+ ngx_imagenext" {class: inx}
d: "Disk\n(originals, variants,\nrecords)"
x: "imagenext-convert\n(bundled)" {class: inx}

"1. The first request": {
  b -> m: "GET /img/a.jpg"
  m -> d: "stat the original,\ncompare the variant\n(or its record)"
  d -> m: "no variant"
  m -> b: "200 JPEG, Vary: Accept"
}
"2. After the response": {
  m -> x: "start for a.jpg"
  x -> d: "read the original"
  x -> x: "convert"
  x -> d: "write a.jpg.webp\n(the original's time)"
}
"3. The next request": {
  b -> m: "GET /img/a.jpg\nAccept: image/webp"
  m -> d: "stat the original,\ncompare the variant\n(or its record)"
  d -> m: "matches"
  m -> b: "200 WebP"
}
"4. After the original is replaced: never the old variant": {
  b -> m: "GET /img/a.jpg"
  m -> d: "stat the original,\ncompare the variant\n(or its record)"
  d -> m: "changed"
  m -> b: "200 JPEG"
  m -> x: "start for a.jpg"
}
```

*Thick borders: image/next. The rest is what you already have.* *Click a diagram to open it at full size.*

Next: [Getting started](./get-started).
