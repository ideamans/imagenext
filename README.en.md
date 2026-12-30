# image/next

**Next-generation images for every small site.**

[日本語](README.md)

image/next is an open-source project that brings small web servers and shared hosting to serving images in
next-generation formats. It comes in six forms, each fitted to a kind of web server: install the one that fits,
and your images are served as WebP and AVIF, far lighter than the formats they replace.

Packages for Linux (apt, dnf), FreeBSD (pkg) and Windows are at [pkg.imagenext.net](https://pkg.imagenext.net/);
the manual is at [www.imagenext.net/en/](https://www.imagenext.net/en/) (sources in [`docs/`](docs/en/guide/index.md)).

| Form | For |
|---|---|
| `imagenext-batch` | One-shot conversion from cron or deploys, also on shared hosting |
| `imagenext-php` | `.htaccess` + PHP for shared hosting |
| `imagenext-watch` | A service that converts images as they change; your web server (Apache, nginx, IIS) branches to them |
| `libapache2-mod-imagenext`, `mod_imagenext` | Apache 2.4 module |
| `libnginx-mod-http-imagenext`, `nginx-module-imagenext` | nginx module |
| `imagenext-server` | A daemon behind your web server, or between a CDN and an origin |

| Library | What |
|---|---|
| [`imagenext-codec`](crates/imagenext-codec) | JPEG/PNG/GIF to WebP/AVIF |
| [`imagenext-core`](crates/imagenext-core) | Configuration, cache layout, optional records, serve decision, conversion slots |
| [`imagenext-worker`](crates/imagenext-worker) | Conversion (also after a response), adoption, batch, reset |

image/next targets small sites on a single server with a local file system. **It is not recommended on large servers,
nor on sites where an unspecified number of people can upload images** (social networks, forums, image hosting): see
[Security notes](https://www.imagenext.net/en/operations/security-notes).
Every form understands the same settings, written in its host's own syntax (TOML for watch, the batch and the server,
directives for Apache, a block for nginx, an array for PHP): see [Configuration](https://www.imagenext.net/en/reference/configuration).

## Signing keys

The repositories and packages at pkg.imagenext.net are signed with these keys.

| Key | Fingerprint |
|---|---|
| OpenPGP ([`imagenext.asc`](https://pkg.imagenext.net/imagenext.asc), expires 2028-12-19) | `0038 487C AFB5 3C19 5CBE 25E9 3B9B 88E0 90BF 00CE` |
| FreeBSD pkg ([`imagenext.pub`](https://pkg.imagenext.net/freebsd/imagenext.pub), SHA-256 of the DER public key) | `46fc834be8c3452b9fd35bec4087fc7f9bc8aa53297baa3ce421f69988f43d38` |

## License

MIT. See [LICENSE](LICENSE). Contributions require signing the CLA; see [CONTRIBUTING.md](CONTRIBUTING.md).
