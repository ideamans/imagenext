---
title: "imagenext-watch"
description: "imagenext-watch is a service that converts a site's images to WebP and AVIF seconds after they change, and prints the nginx, Apache and IIS configuration that serves them."
---

# imagenext-watch

Apache and nginx can already look at what a browser accepts and answer with the JPEG or the WebP version of the
same image. When an image has no WebP version, they can send the JPEG instead.

`imagenext-watch` uses that feature to put a site on WebP. It runs as a service and watches the document root:
a few seconds after an image is added or replaced, its WebP version is ready; when an image is deleted, its WebP
version goes too. `imagenext-watch` also prints the web server configuration. Without changing HTML or image URLs,
the images are served as WebP automatically. No module, no cron.

AVIF versions work the same way ([Conversion policies](../guide/policies)). This manual calls WebP and AVIF versions
**variants**, and the images you uploaded **originals**.

## How it fits together

![How the watch form fits together](/figures/en/watch/1-01.webp)

1. The browser requests an image.
2. If the image has a WebP version and the browser accepts WebP, the web server reads the WebP version.
3. It returns the WebP or the JPEG. Up to here this is a standard web server feature; image/next takes no part.
4. You, a deploy or a CMS add, replace or delete an original, and the operating system notifies `imagenext-watch`.
5. `imagenext-watch` reads the original and writes its WebP version into a tree with the same layout, a few seconds later; it removes the WebP versions of deleted images. Once a day it also checks the whole tree (an **inventory**).
6. `imagenext-watch` also writes the web server rules (nginx, Apache `.htaccess`, IIS). You add them once.

*Thick blue borders: image/next; the rest is what you already have.*

<a href="/animations/en/watch.html" target="_blank" rel="noopener">Watch the animation</a> · <small>Icons: <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a> (CC BY 4.0)</small>

## Advantages and drawbacks

**Advantages**

- New and replaced images are served as variants within seconds, without waiting for a scheduled run
- Works with nginx, Apache and IIS alike
- The web server serves on its own, so requests cost nothing extra
- No cron to set up: the service converts after changes and runs its own inventories

**Drawbacks**

- Needs a machine where you can run a service (systemd, rc.d, or a Windows service)
- For a few seconds after an original is replaced, the old variant is still served
- You must be able to change the web server configuration

## Watch or batch

Both forms serve the same way: the web server's own rules serve the variants under `<root>/imagenext/`. They differ
in what runs the conversion.

| | imagenext-watch | [imagenext-batch](../batch/) |
|---|---|---|
| Runs as | a service | cron, a deploy hook, or [your CGI with a web cron](../batch/cgi) |
| New and replaced images | converted seconds later | converted at the next run |
| Configuration | always `/etc/imagenext/watch.toml` | a file, or `--root` alone |
| Fits | a VPS, a dedicated server, Windows Server | also shared hosting without resident processes |

**Use imagenext-watch when you can run a service; use imagenext-batch where you cannot**, for example on shared
hosting. Each works on its own. If both are installed for the same site, they share its state directory: while
`imagenext-watch` runs, a `run` of `imagenext-batch` exits at once with code `3` and is not needed.

For freshness checked on every request, use the [Apache module](../apache-module/), the
[nginx module](../nginx-module/) or the [Web server](../server/).

## What it does

| Change | What `imagenext-watch` does |
|---|---|
| An image is added or replaced | waits until it has not changed for `settle`, then converts it |
| An image is deleted | removes its variants, marks and records |
| A directory is moved or renamed | walks the new path; removes what belonged to the old one |
| Many changes at once (a deploy) | handles them as an inventory instead of one by one |
| Notifications were lost | runs an inventory now |
| On the `inventory` schedule, and at start | runs an inventory: converts what is missing, removes what is left over |

| Command | |
|---|---|
| (no command) | run the watcher in the foreground; this is what the service runs |
| `gen nginx` / `gen htaccess` / `gen iis` | print the serving configuration |
| `service install` / `service uninstall` | register or remove the service (archives and Windows; the packages include it) |
| `check`, `status` | verify the setup, see counts |

All commands: [Commands](./cli).

## Requirements

| | |
|---|---|
| Platforms | Linux x86_64 / aarch64, FreeBSD amd64 / arm64, Windows x64, as a service; macOS arm64 for testing, in the foreground |
| Change notifications | inotify (Linux), kqueue (FreeBSD: directories only, [details](./operations#freebsd-directories-only)), FSEvents (macOS), ReadDirectoryChangesW (Windows) |
| Service | systemd and rc.d: installed by the packages, disabled; Windows: registered with `service install` ([per operating system](../reference/configuration#per-operating-system)) |
| Disk | the originals and the cache on a local file system; variants usually take 25-50 % of the originals |

## Install

After adding the pkg.imagenext.net repository once ([Installation](../guide/install)):

```sh
sudo apt install imagenext-watch    # Debian / Ubuntu
sudo dnf install imagenext-watch    # RHEL-compatible
pkg install imagenext-watch         # FreeBSD
```

Windows uses the install script. Writing `watch.toml`, the web server rules and starting the service:
[Getting started](./get-started).

## The flow in detail

The web server decides by whether the variant file exists; `imagenext-watch` creates variants when originals change.

```d2 The watch flow: an image is uploaded, imagenext-watch converts it, the next request gets the variant
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "Browser"
w: "Web server"
d: "Disk\n(originals, variants)"
x: "imagenext-watch" {class: inx}
u: "Upload / deploy"

"1. A new image arrives": {
  u -> d: "write img/a.jpg"
  d -> x: "change notification"
}
"2. A request before conversion": {
  b -> w: "GET /img/a.jpg"
  w -> d: "a.jpg.webp exists?"
  d -> w: "no"
  w -> b: "200 JPEG (original)"
}
"3. A few seconds later": {
  x -> d: "read the original"
  x -> x: "convert"
  x -> d: "write a.jpg.webp"
}
"4. The next request": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> d: "a.jpg.webp exists?"
  d -> w: "yes"
  w -> b: "200 WebP\nVary: Accept"
}
```

*Thick borders: image/next. The rest is what you already have.* *Click a diagram to open it at full size.*

Next: [Getting started](./get-started).
