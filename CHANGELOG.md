# Changelog

Each package is versioned on its own (tags `<package>-v<version>`): `imagenext-batch`, `imagenext-php`,
`imagenext-watch`, `mod_imagenext` (Apache module), `nginx-module-imagenext` (nginx module), `imagenext-server`.
Packages that share a cache agree on the cache layout, not on a version. Versions follow
[Semantic Versioning](https://semver.org/): a fix is a patch release, a new feature or setting a minor release.
Security fixes are marked **Security**. Each entry names the packages it released.

## Unreleased

- Apache module, nginx module, PHP: after a deploy that rewrote the images without changing them (a checkout,
  `rsync -a`), the first request for one of them re-stamps every rewritten image in one pass (`restamp.sweep`),
  without a conversion slot. Before, with `jobs = 1`, the images of a page found the slot busy and about one image
  per page view was re-stamped, so most requests got originals until the next deploy (#4).

## 2026-12-21: every package 1.0.1

- Apache module, nginx module: upgrading the package makes the running web server load the new module (Apache with
  a graceful reload, nginx with its online upgrade, since `nginx -s reload` keeps the module it loaded first), after
  a configuration test.
- Package repository: security fixes are marked in the dnf repositories' `updateinfo`.
- Documentation: automatic updates with unattended-upgrades and dnf-automatic.

## 2026-12-21: every package 1.0.0

First release: batch, PHP, watch, Apache module, nginx module and web server.
