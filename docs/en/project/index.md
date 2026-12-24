---
title: Status and roadmap
description: What image/next ships today, on which platforms, and what comes next.
---

# Status and roadmap

All six forms are released as packages, together and at one version (image/next 1.0.3: `imagenext-batch 1.0.3`, …). The version of each
package is on [pkg.imagenext.net](https://pkg.imagenext.net/).

## Today

| Form | Package | Platforms |
|---|---|---|
| [Batch](../batch/) | `imagenext-batch` | Linux (apt, dnf), FreeBSD (pkg), Windows (install script), macOS (archive, for testing) |
| [PHP](../php/) | `imagenext-php` (a zip) | shared hosting with PHP 7.4 or later on Linux x86-64 / ARM64 and FreeBSD |
| [Watch](../watch/) | `imagenext-watch` | Linux, FreeBSD, Windows |
| [Apache module](../apache-module/) | `mod_imagenext` | Debian 12, 13, Ubuntu 22.04, 24.04, RHEL-compatible 8, 9, 10, Amazon Linux 2023, FreeBSD |
| [nginx module](../nginx-module/) | `ngx_imagenext` | the same distributions, against their own nginx |
| [Web server](../server/) | `imagenext-server` | Linux, FreeBSD, Windows |

Packages sharing a cache agree on its layout, not on a release: see [Upgrades](../operations/upgrades).

## Next

| | |
|---|---|
| Windows catalogs | winget, Chocolatey and Scoop packages (until then, the install script) |
| FreeBSD 14 | packages built on FreeBSD 14 (today they need 15) |
| Upstream distributions | inclusion in Debian, Fedora / EPEL and FreeBSD ports, with reproducible builds from source |

Every package works on its own; combining them adds features (for example, `imagenext-batch` next to a
module converts ahead of traffic). An idea under consideration: `imagenext-cleaner`, which cleans the cache by
rules (variants of deleted originals, images not requested for a while).
