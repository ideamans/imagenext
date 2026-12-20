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

image/next targets small sites on a single server with a local file system.
Every form understands the same settings, written in its host's own syntax (TOML for watch, the batch and the server,
directives for Apache, a block for nginx, an array for PHP): see [Configuration](https://www.imagenext.net/en/reference/configuration).

## License

MIT. See [LICENSE](LICENSE). Contributions require signing the CLA; see [CONTRIBUTING.md](CONTRIBUTING.md).
