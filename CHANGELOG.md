# Changelog

Every package is released together at one version (tag `v<version>`, from 1.0.2): `imagenext-batch`,
`imagenext-php`, `imagenext-watch`, `mod_imagenext` (Apache module), `nginx-module-imagenext` (nginx module),
`imagenext-server`. 1.0.0 and 1.0.1 were tagged per package (`<package>-v<version>`). Versions follow
[Semantic Versioning](https://semver.org/): a fix is a patch release, a new feature or setting a minor release.
Security fixes are marked **Security**. Each entry names the packages it changes; the others are rebuilt unchanged.

## Unreleased

## 2026-12-30: 1.0.4

Every package is released at 1.0.4.

- **Security**, all packages: AVIF with `preset = "fast"` crashed on images of about 1500 x 1500 pixels or more when the
  encoder used two threads or more (the default): the bundled aom does not handle the more than 512 tiles the preset asked for. The preset now uses automatic tiling like the
  others, at the same speed and with files about 4 % smaller; images already converted stay valid. The default settings
  (`policy = "webp"`) and the other presets were not affected.
- **Security**, all packages: an image whose conversion ends with the process (a crash, out of memory) is given up after three
  times (a `.none` mark, the original is served) instead of being tried again for ever.
- **Security**, imagenext-server (proxy mode): an origin's body is written to disk as it arrives instead of being collected in memory,
  and a slow image no longer delays others. Only images are relayed, by `Content-Type` or content: a page answered under
  an image's name gives `502`. A path below another image (`/a.png/x.png`) is passed
  through and not stored. On Windows and macOS, a URL spelled in another case no
  longer replaces the copy.
- **Security**, imagenext-server: when more than half of the connections are taken, one client address gets at most 128; clients that
  read less than 64 KB in a minute of waiting are dropped; a FIFO under `root` no longer blocks a thread.
- **Security**, imagenext-batch, imagenext-watch, imagenext-server: run as root, `log.file` is no longer written through a symbolic or hard link
  another user placed.
- All packages: `exclude` ignores case beyond ASCII on Windows and macOS (`CAFÉ/`).
- FreeBSD: packages for FreeBSD 14 (amd64) as well as 15, from one build on 14.5.
- Documentation: *Security notes*. image/next is not recommended on large servers, nor on sites where an unspecified number of
  people can upload images.

## 2026-12-25: 1.0.3

Every package is released at 1.0.3.

- Documentation: every form's overview has an *Install* section with the commands, *Choosing a form* shows how to
  try `imagenext-batch` with the install script, and the Apache and nginx serving pages point to the modules.
- All packages: PNG is encoded to WebP losslessly by default (`webp.lossless_png = true`, `cwebp -lossless`);
  `lossless_png = false` keeps the lossy encoding. JPEG, GIF and AVIF are unchanged. The default is a conversion
  setting, so caches built by an earlier version are stale: imagenext-watch, imagenext-server, PHP and the modules'
  converter reset and convert again by themselves; with imagenext-batch run `reset` and then `run`. Sites that set
  `lossless_png` keep their cache (#13).

## 2026-12-24: 1.0.2

Every package is released at 1.0.2. imagenext-watch and imagenext-server are rebuilt without a change of their own;
imagenext-batch changes only `convert --stdin` (the path PHP uses).

- Apache module, nginx module, PHP: after a deploy that rewrote the images without changing them (a checkout,
  `rsync -a`), the first request for one of them re-stamps every rewritten image in one pass (`restamp.sweep`),
  without a conversion slot. Before, with `jobs = 1`, the images of a page found the slot busy and about one image
  per page view was re-stamped, so most requests got originals until the next deploy (#4).
- Releases: every package is released together at one version, tagged `v<version>` (#5).

## 2026-12-21: every package 1.0.1

- Apache module, nginx module: upgrading the package makes the running web server load the new module (Apache with
  a graceful reload, nginx with its online upgrade, since `nginx -s reload` keeps the module it loaded first), after
  a configuration test.
- Package repository: security fixes are marked in the dnf repositories' `updateinfo`.
- Documentation: automatic updates with unattended-upgrades and dnf-automatic.

## 2026-12-21: every package 1.0.0

First release: batch, PHP, watch, Apache module, nginx module and web server.
