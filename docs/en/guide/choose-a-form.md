---
title: Choosing a form
description: Which image/next form to use, depending on what your hosting lets you install and configure, and how the forms differ.
---

# Choosing a form

Every form serves the same variants from the same cache; they differ in **who decides, who serves and who
converts**, and therefore in what they need from your hosting.

::: warning Not recommended for every site
image/next is made for small sites on one server. It is not recommended on large servers, nor on sites where an
unspecified number of people can upload images, whatever the form: see [Security notes](../operations/security-notes).
:::

::: tip Try it first
On Linux, FreeBSD or macOS, the install script puts `imagenext-batch` in place without root, and `--root` converts a
directory of images with the default settings (the variants go to `./public/imagenext`; the originals are not touched):

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
imagenext-batch run --root ./public
```

For a site, pick a form below; each one starts with an overview and a *Getting started* page. Packages:
[Installation](./install).
:::

*In the diagrams, thick borders are image/next; the rest is what you already have. Click a diagram to open it at full size.*

### [Watch](../watch/)

The web server decides by whether a variant file exists. `imagenext-watch` runs as a service, is notified when an original changes and makes its variant a few seconds later.

```d2 Watch: the web server serves originals or variants, imagenext-watch makes variants when originals change
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "Browser accepting\nWebP / AVIF" {shape: person}
old: "Other browser" {shape: person}
web: "nginx / Apache / IIS\n(built-in branching)"
disk: "Document root" {
  orig: "Original\nimg/a.jpg" {shape: page}
  var: "Variant\nimagenext/img/a.jpg.webp" {shape: page}
}
up: "upload / deploy" {shape: oval}
watch: "imagenext-watch\n(service)" {class: inx}

new -> web: "request"
old -> web: "request"
web -> disk.var: "variants to browsers\nthat accept them"
web -> disk.orig: "originals to other browsers\nand when there is\nno variant"
up -> disk.orig: "add, replace, delete"
disk.orig -> watch: "change notification,\nread"
watch -> disk.var: "convert and write\nseconds later"
```

**Advantages**

- New and replaced images become variants within seconds; deploys need nothing extra
- Works with nginx, Apache and IIS alike
- The web server serves on its own, so requests cost nothing extra

**Drawbacks**

- Needs a machine where you can run a service (systemd, rc.d, or a Windows service)
- For a few seconds after an original is replaced, the old variant is still served
- You must be able to change the web server configuration

### [Batch](../batch/)

The web server decides by whether a variant file exists. The batch, run regularly by cron or a deploy, makes variants from the originals.

```d2 Batch: the web server serves originals or variants, the batch makes variants from originals
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "Browser accepting\nWebP / AVIF" {shape: person}
old: "Other browser" {shape: person}
web: "nginx / Apache / IIS\n(built-in branching)"
disk: "Document root" {
  orig: "Original\nimg/a.jpg" {shape: page}
  var: "Variant\nimagenext/img/a.jpg.webp" {shape: page}
}
cron: "cron / deploy" {shape: oval}
batch: "imagenext-batch" {class: inx}

new -> web: "request"
old -> web: "request"
web -> disk.var: "variants to browsers\nthat accept them"
web -> disk.orig: "originals to other browsers\nand when there is\nno variant"
cron -> batch: "runs regularly"
disk.orig -> batch: "read"
batch -> disk.var: "convert and write"
```

**Advantages**

- Nothing runs permanently: the web server configuration and a way to run the batch are all it needs
- Works with nginx, Apache and IIS alike
- The web server serves on its own, so requests cost nothing extra

**Drawbacks**

- New images are not converted until the batch runs
- After you replace an original, the old variant is served until the next batch
- You must be able to change the web server configuration

Watch and batch serve the same way with the same rules. **Use watch when you can run a service; use the batch where
you cannot**, for example on shared hosting.

### [PHP](../php/)

Apache hands image requests to PHP, which checks the original against its variant, serves the right one and starts the bundled batch when the variant is missing or old.

```d2 PHP: Apache hands image requests to PHP, which serves the variant or the original and starts the bundled batch
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "Browser accepting\nWebP / AVIF" {shape: person}
old: "Other browser" {shape: person}
web: "Apache\n(.htaccess)"
disk: "Document root" {
  orig: "Original\nimg/a.jpg" {shape: page}
  var: "Variant\nimagenext/img/a.jpg.webp" {shape: page}
}
php: "imagenext.php" {class: inx}
batch: "imagenext-batch\n(bundled)" {class: inx}

new -> web: "request"
old -> web: "request"
web -> php: "every image request"
php -> disk.var: "variants to browsers\nthat accept them"
php -> disk.orig: "originals to other\nbrowsers, or while\nconverting"
php -> batch: "start in the background"
disk.orig -> batch: "read"
batch -> disk.var: "convert and write"
```

**Advantages**

- Needs only .htaccess and PHP, so it fits shared hosting
- A new image starts converting on its first request
- Checks the original on every request, so a replaced original never gets its old variant

**Drawbacks**

- Requires Apache (.htaccess)
- PHP must be allowed to start a program
- Every image request runs PHP, which counts against the host's PHP process limit (`'serve' => 'direct'` lets Apache
  send variants, and then replaced originals wait for cron)

### [Web server](../server/)

Place it behind your web server or CDN. It reads a directory of originals (or an origin server in proxy mode) and keeps a cache directory; it checks the original against its variant on every request, and its built-in worker converts.

```d2 imagenext-server: placed behind a web server or CDN, converts originals into the cache
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "Browser accepting\nWebP / AVIF" {shape: person}
old: "Other browser" {shape: person}
web: "Web server / CDN"
server: "imagenext-server" {
  class: inx
  serve: "Serving" {class: inx}
  worker: "Conversion worker" {class: inx}
}
orig: "Originals\n(directory or origin server)" {
  a: "img/a.jpg" {shape: page}
}
cache: "Cache directory" {
  var: "img/a.jpg.webp" {shape: page}
}
rec: "Records\n(state directory)" {shape: cylinder}

new -> web: "request"
old -> web: "request"
web -> server.serve: "forwards image requests"
server.serve -> cache.var: "variants to browsers\nthat accept them"
server.serve -> orig.a: "originals to other browsers\nand when there is\nno variant"
server.serve -> server.worker: "no variant:\nconvert after\nthe response"
orig.a -> server.worker: "read"
server.worker -> cache.var: "convert and\nwrite variants"
server.worker -> rec: "write records"
```

**Advantages**

- Sits behind your web server or CDN with few changes to them
- Checks the original on every request, so a replaced original never gets its old variant
- In proxy mode it also handles originals on another server

**Drawbacks**

- Needs a place to run a daemon (a VPS, a dedicated server, a container)
- Image requests pass through one more hop
- One more process to monitor and restart

### [Apache module / nginx module](../apache-module/)

The web server itself checks the original against its variant on every request. Without a variant it sends the original and, after the response, starts the converter bundled in the package for that image.

```d2 Modules: the module decides, the bundled imagenext-convert converts after the response
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "Browser accepting\nWebP / AVIF" {shape: person}
old: "Other browser" {shape: person}
web: "Apache / nginx\n+ module" {class: inx}
orig: "Document root" {
  a: "Original\nimg/a.jpg" {shape: page}
}
cache: "Cache directory" {
  var: "img/a.jpg.webp" {shape: page}
}
rec: "Records\n(state directory)" {shape: cylinder}
watch: "imagenext-convert\n(bundled, started\nin the background)" {class: inx}

new -> web: "request"
old -> web: "request"
web -> cache.var: "variants to browsers\nthat accept them"
web -> orig.a: "originals to other browsers\nand when there is\nno variant"
web -> watch: "no variant: start it\nafter the response"
orig.a -> watch: "read"
watch -> cache.var: "convert and\nwrite variants"
watch -> rec: "write records"
```

**Advantages**

- The web server decides by itself: no extra hop, the fastest way to serve
- Checks the original on every request, so a replaced original never gets its old variant
- Nothing else to install or keep running: the converter is in the package and runs only when needed

**Drawbacks**

- Installing the package and the module needs administrator rights on the server
- The module must match the web server version
- Variants of deleted originals stay on disk (they are never served)


## Pick by what you can do

```d2 Choosing a form
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
grid-rows: 6
grid-columns: 2
grid-gap: 40

q0: "Install packages and\nserver modules?" {shape: diamond}
a0: "Apache / nginx module" {class: inx}
q1: "Run a daemon behind the\nweb server or the CDN?" {shape: diamond}
a1: "imagenext-server" {class: inx}
q2: "Edit the web server config\nand run a service?" {shape: diamond}
a2: "imagenext-watch\n+ web server branching" {class: inx}
q3: "Use PHP that may\nrun programs?" {shape: diamond}
a3: "imagenext-php" {class: inx}
q4: "Edit the web server config\nand run a program regularly?" {shape: diamond}
a4: "imagenext-batch\n+ web server branching" {class: inx}
q5: "Convert on another machine\nand upload"
pad: "" {style.opacity: 0}

q0 -> a0: yes
q0 -> q1: no
q1 -> a1: yes
q1 -> q2: no
q2 -> a2: yes
q2 -> q3: no
q3 -> a3: yes
q3 -> q4: no
q4 -> a4: yes
q4 -> q5: no
```

| Form | Needs | Freshness check | Conversion starts |
|---|---|---|---|
| [Batch](../batch/) with [nginx](./serve-nginx), [Apache](./serve-apache) or [IIS](./serve-iis) | the web server configuration, and a way to run the batch (cron, deploys, or [your CGI with a web cron](../batch/cgi)) | each batch run | each batch run |
| [PHP](../php/) | `.htaccess` and PHP | every request (`'serve' => 'direct'`: each cron run) | on the first request |
| [Watch](../watch/) with [nginx](./serve-nginx), [Apache](./serve-apache) or [IIS](./serve-iis) | the web server configuration, and a service (systemd, rc.d, Windows) | seconds after a change | seconds after a change |
| [Apache module](../apache-module/) / [nginx module](../nginx-module/) | packages and server modules | every request | on the first request |
| [Web server](../server/) (imagenext-server) | a daemon behind the web server, or between a CDN and an origin | every request | on the first request |

**Freshness** is how soon a replaced original stops being answered with its old variant. With watch and the batch,
the web server serves a variant as long as its file exists: watch replaces it seconds after the change; with the batch,
run it right after deploying images.

## Platforms

| | Linux x86_64 / aarch64 | FreeBSD amd64 / arm64 | macOS arm64 (testing) | Windows x64 |
|---|:---:|:---:|:---:|:---:|
| `imagenext-batch` | ✓ | ✓ | ✓ | ✓ |
| `imagenext-php` | ✓ | ✓ | | |
| `imagenext-watch` | ✓ | ✓ | ✓ | ✓ |
| Apache module | ✓ | ✓ | | |
| nginx module | ✓ | archive | | |
| `imagenext-server` | ✓ | ✓ | ✓ | ✓ |

Every ✓ can be installed with that system's package manager. Watch and the server run as a service on Linux, FreeBSD
and Windows (the Linux and FreeBSD packages include it). macOS is for development and testing: the programs run in the
foreground there, and it is not supported in production.
Channels and versions: [Installation](./install); tested versions: [support policy](../project/support).

## If none of these work

If the host can run no program at all, convert on another machine and upload the variants:
[Converting on another machine](../batch/offline).

## Moving between forms

All forms understand the same [settings](../reference/configuration) and share the
[cache layout](../reference/cache-layout). Moving from the batch to watch needs nothing but the
service: both use `<root>/imagenext` and the same state directory. Starting with the batch and moving to a module
later needs no reconversion: point the module's `cache_dir` at the batch's cache directory, or move it; the state
directory (`/var/lib/imagenext/<site>/state` on Linux) is already the same. Copy the
values, not the file: each form writes the settings in its own syntax and has its own defaults.
