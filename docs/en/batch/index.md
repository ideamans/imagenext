---
title: "imagenext-batch"
description: "imagenext-batch converts a site's images to WebP and AVIF and generates the nginx, Apache and IIS configuration that serves them."
---

# imagenext-batch

Apache and nginx can already look at what a browser accepts and answer with the JPEG or the WebP version of the
same image. When an image has no WebP version, they can send the JPEG instead.

`imagenext-batch` uses that feature to put a site on WebP. A scheduled batch run makes a WebP version of every image on the
site and keeps them up to date as a tree. `imagenext-batch` also prints the web server configuration. Without changing HTML or
image URLs, the images are served as WebP automatically. No module, no daemon.

AVIF versions work the same way ([Conversion policies](../guide/policies)). This manual calls WebP and AVIF versions
**variants**, and the images you uploaded **originals**.

## How it fits together

![How the batch form fits together](/figures/en/batch/1-01.webp)

1. The browser requests an image.
2. If the image has a WebP version and the browser accepts WebP, the web server reads the WebP version.
3. It returns the WebP or the JPEG. Up to here this is a standard web server feature; image/next takes no part.
4. cron or similar starts `imagenext-batch` on a schedule.
5. `imagenext-batch` reads the originals and writes a WebP tree with the same layout. New and replaced images are converted in the next run; WebP versions of deleted images are removed.
6. `imagenext-batch` also writes the web server rules (nginx, Apache `.htaccess`, IIS). You add them once.

*Thick blue borders: image/next; the rest is what you already have.*

<a href="/animations/en/batch.html" target="_blank" rel="noopener">Watch the animation</a> · <small>Icons: <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a> (CC BY 4.0)</small>

## Advantages and drawbacks

**Advantages**

- Nothing runs permanently: the web server configuration and a way to run the batch are all it needs
- Works with nginx, Apache and IIS alike
- The web server serves on its own, so requests cost nothing extra

**Drawbacks**

- New images are not converted until the batch runs
- After you replace an original, the old variant is served until the next batch
- You must be able to change the web server configuration

## When to use it

- You can edit the configuration of nginx, Apache (`.htaccess` is enough) or IIS.
- You can run the batch after deploys and on a schedule: cron, a deploy script, or, without cron,
  [your own CGI called by a web cron service](./cgi).
- **Freshness is per batch run**: after an original is replaced, the web server keeps serving the old
  variant until the next run.

**Where you can run a service, use [imagenext-watch](../watch/) instead**: it serves the same way, with the same
rules, and converts new and replaced images seconds after they change. The batch is for where you cannot, such as
shared hosting. For freshness on every request, use the [Apache module](../apache-module/), the
[nginx module](../nginx-module/) or the [Web server](../server/). On shared hosting with PHP,
[PHP](../php/) converts on demand.

## What it does

| Command | |
|---|---|
| `run` | convert what needs it, remove variants of deleted originals |
| `gen nginx` / `gen htaccess` / `gen iis` | print the serving configuration |
| `check`, `status`, `explain` | verify the setup, see counts, see a decision |
| `reset` | remove everything it wrote |

PHP bundles it, and the modules bundle a converter built from the same code; installed next to them, it adds
converting ahead of traffic and the status commands. All commands: [Commands](./cli).

## Requirements

| | |
|---|---|
| Platforms | Linux x86_64 / aarch64, FreeBSD amd64 / arm64, Windows x64; macOS arm64 for testing |
| Disk | the cache on a local file system, usually 25-50 % of the originals |

## Install

Install the package after adding the pkg.imagenext.net repository once ([Installation](../guide/install)). To try it
right away, without root, use the install script and convert a directory of images:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
imagenext-batch run --root ./public
```

`--root` alone converts that directory with the default settings and writes the variants to `./public/imagenext`;
the originals are not touched. If the directory the script installed to is not on your `PATH`, the script says so.
The steps for a site are in [Getting started](./get-started).

## The flow in detail

The web server decides by whether the variant file exists; the batch creates variants.

```d2 The batch flow: a request before conversion, the batch run, the next request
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
x: "imagenext-batch" {class: inx}
c: "cron / deploy"

"1. A request before conversion": {
  b -> w: "GET /img/a.jpg"
  w -> d: "a.jpg.webp exists?"
  d -> w: "no"
  w -> b: "200 JPEG (original)"
}
"2. The batch runs": {
  c -> x: "run"
  x -> d: "read the originals"
  x -> x: "convert"
  x -> d: "write a.jpg.webp"
}
"3. The next request": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> d: "a.jpg.webp exists?"
  d -> w: "yes"
  w -> b: "200 WebP\nVary: Accept"
}
```

*Thick borders: image/next. The rest is what you already have.* *Click a diagram to open it at full size.*

Next: [Getting started](./get-started).
