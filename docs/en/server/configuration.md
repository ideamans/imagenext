---
title: "Configuration"
description: "The settings of imagenext-server in /etc/imagenext/server.toml, for local and proxy mode, its default directories and the reverse proxy configuration."
---

# Configuration

## The settings file

`imagenext-server` reads `/etc/imagenext/server.toml` (Windows: `%ProgramData%\imagenext\server.toml`), or the file
given with `--config`. Keys are flat; only `webp`, `avif` and `log` are tables.

```toml
root = "/var/www/html"
listen = "127.0.0.1:8090"
policy = "webp"
short_cache = "5s"
long_cache = "1d"

[webp]
quality = 80
```

Unknown keys are errors, and `imagenext-server check` reports them. A file written for another form (the batch's
`batch.toml`, for example) is not meant for the server: copy the values, not the file.

## Server settings

| Key | Default | |
|---|---|---|
| `listen` | `"127.0.0.1:8090"` | `host:port` or `unix:/path` |
| `origin` | none | set it to switch to [proxy mode](./proxy): `https://origin.example.com` |
| `origin_host` | the origin's host | proxy mode: `Host` header sent to the origin |
| `origin_timeout` | `"10s"` | proxy mode: give up on the origin after this long |
| `error_cache` | `"10s"` | proxy mode: remember an origin error this long before asking again |
| `revalidate` | `"1h"` | proxy mode: a fetched original is fresh this long; after that the next request revalidates it with the origin before responding |
| `debug_header` | `false` | send `X-Imagenext` with the decision |

Everything else (`root`, `cache_dir`, `state_dir`, `policy`, `short_cache`, `long_cache`, `jobs`, `log` …) is
common to every form: [Configuration](../reference/configuration).

## Directories

| Key | Local mode | Proxy mode |
|---|---|---|
| `root` | required: the document root | `/var/lib/imagenext/<site>/originals`, where fetched originals are kept |
| `cache_dir` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/cache` |
| `state_dir` | `/var/lib/imagenext/<site>/state` | `/var/lib/imagenext/<site>/state` |

`<site>` is the root's path with `/` replaced by `-` in local mode (`/var/www/html` → `var-www-html`), and the
origin's host in proxy mode (`origin.example.com`). Several sites on one machine therefore never share a directory.
Nothing the daemon writes needs to be inside the document root: it serves the variants itself. The package creates
`/var/lib/imagenext` (owned by root); the unit creates the site's directory with root privileges before the daemon
starts and hands it to the web server's user ([the user that converts](../reference/configuration#service-user)). On Windows, `/var/lib/imagenext` is `%ProgramData%\imagenext`. See
[Defaults per form](../reference/configuration#defaults-per-form) and [Cache layout](../reference/cache-layout).

The state directory belongs to the site, not to the server: every image/next package on the same site uses the same
one, so an `imagenext-batch` alongside works under the same locks and records. A state directory records the
`cache_dir` it belongs to; the daemon refuses one bound to another cache directory (`state.mismatch`, exit code 2)
and says which settings to align.

## UNIX socket

```toml
listen = "unix:/run/imagenext/imagenext.sock"
```

```nginx
proxy_pass http://unix:/run/imagenext/imagenext.sock;
```

The web server user needs write access to the socket (the package's systemd unit sets the group).

## Reverse proxy

- Pass the browser's `Accept` header (nginx does by default; keep it if you rewrite headers).
- If the reverse proxy caches (`proxy_cache`), it must honor `Vary: Accept`; nginx does.
- Only route image paths to the daemon; everything else stays with your web server.

## Non-image paths

Requests the daemon receives for files that are not in scope (other extensions, excluded paths) are served
as plain static files, so routing a whole directory to it is safe.
