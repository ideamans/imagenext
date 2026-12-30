# imagenext-server — reference for AI agents

imagenext-server is the image/next daemon. It runs BEHIND a web server (nginx, Apache) or a CDN and answers only
image requests (`*.jpg`, `*.jpeg`, `*.png`, `*.gif`) with the WebP/AVIF variant or the original, depending on the
browser's `Accept` header. It converts an image after the first response with its own threads (`jobs`); no cron.

## Modes

- **local** (`root` set, no `origin`): originals are read from the document root. The original is `stat`ed on every
  request; a replaced original is never answered with its old variant.
- **proxy** (`origin = "https://…"`): originals are fetched from the origin and copied to `root` (default
  `/var/lib/imagenext/<origin host>/originals`). A copy is fresh for `revalidate` (default `1h`); after that the next
  request revalidates it with the origin BEFORE responding (`If-None-Match` / `If-Modified-Since`). `304` keeps it,
  `200` replaces it (original now, convert after), `404` removes the copy and its variants; `401` / `403` / `410` remove them too and pass the origin's answer through
  (a copy is never served past a refusal). Origin errors serve the copy
  if there is one, else pass the origin's answer through (`502` unreachable, `504` after `origin_timeout`). Errors and
  `404` / `401` / `403` / `410` are remembered for `error_cache` (default `10s`). Queries are part of the identity (`/a.jpg?w=300` and
  `?w=600` are two originals; anyone can add queries, so watch the disk or strip unused queries in front). Cookies and
  `Authorization` are never sent to the origin; images are asked for by the canonical path of their copy (`%61` → `a`),
  a decoded `{q}` in a path is `400`. Remembered replies drop `Set-Cookie` (1,024 kept at most). Below `min_free` no new
  copies are stored (passed through). Non-image requests (no extension in `extensions`) get 404 and never reach the
  origin; images it does not convert (exclude, size limits) are passed through, not stored.

## Commands

```text
imagenext-server [--config <path>] [--listen <addr>]     run in the foreground (what the services run)
imagenext-server check                                   validate settings and access; changes nothing (exit 0 ok, 2 invalid, 1 problem)
imagenext-server prepare [--user U] [--dry-run]          as root: create /var/lib/imagenext/<site> and hand it to U
imagenext-server version | llm
imagenext-server service install | uninstall [--user U] [--yes | --dry-run] [--json]
```

Config file: `--config`, else `$IMAGENEXT_CONFIG`, else `/etc/imagenext/server.toml` (FreeBSD
`/usr/local/etc/imagenext/server.toml`, Windows `%ProgramData%\imagenext\server.toml`).

`service install` is ONLY for archive installs and Windows; the Linux and FreeBSD packages already ship the unit / rc.d
script (`systemctl enable --now imagenext-server`, `sysrc imagenext_server_enable=YES && service imagenext_server start`).
It prints the plan, asks `Proceed? [y/N]`, checks every step (root, systemd/rc.d, config, user access, no foreign
unit), then acts. Exit: 0 done or nothing to do, 5 nothing changed (declined, no terminal without `--yes`, a check
failed), 1 a step failed and was undone. In scripts use `--yes`; to only look use `--dry-run`.

## Settings (server.toml, flat keys; tables only `[webp]`, `[avif]`, `[log]`)

| Key | Default | |
|---|---|---|
| `listen` | `"127.0.0.1:8090"` | `host:port` or `unix:/path` (socket mode 0660) |
| `root` | required in local mode | proxy: `/var/lib/imagenext/<host>/originals` |
| `cache_dir`, `state_dir` | `/var/lib/imagenext/<site>/cache`, `…/state` | `<site>` = root path with `-` (`var-www-html`) or the origin host |
| `origin`, `origin_host`, `origin_timeout` (`10s`), `error_cache` (`10s`), `revalidate` (`1h`) | | proxy mode only; setting them without `origin` is an error |
| `policy` | `webp` | `webp`, `avif`, `smallest` (both encoded; WebP kept, AVIF only where smaller than the WebP, else a `.none` mark) |
| `short_cache`, `long_cache` | unset | `Cache-Control: public, max-age=…`; unset = no header. Set BOTH behind a CDN (`5s`, `1d`) |
| `jobs` | `1` | conversions at once |
| `min_size`, `max_size` | `5KB`, `10MB` | originals at or below `min_size` or above `max_size` are served as they are (a `.none` mark, never converted); `"0"` = no limit (proxy copies stay at most 64MB) |
| `min_free` | `1GB` | below it: no conversions, originals served, `disk.low` logged; proxy: no new copies |
| `debug_header` | `false` | `X-Imagenext: variant=webp` / `original; reason=not-converted-yet; converting` / `original; reason=rejected` |

Durations take units (`5s`, `1h30m`); unknown keys are errors.

## HTTP behavior

- Every response: `X-Content-Type-Options: nosniff`. Proxy: origin replies with `Cache-Control: private` / `no-store`
  pass through, never copied or converted.
- At most 4096 connections (`net::MAX_CONNECTIONS`); request head within 30 s; a client taking less than 64 KB in 60 s of
  waiting is dropped (`StallGuard`). Above 2048 connections, at most 128 per public client address.
- Proxy: a `200` that is not an image (`Content-Type`, else the first bytes) is an origin error (`502`).
- `GET` and `HEAD` only (others `405`). `ETag`, `Last-Modified`, `304`, one `Range` (`206`/`416`).
- First request for an image: the original (short cache, `Vary: Accept`), converted after the response; a request a
  moment later gets the variant (`Content-Type: image/webp`, `Vary: Accept`, long cache).
- Only explicit `image/webp` / `image/avif` in `Accept` count; `*/*` does not.
- `400` for bad paths (`..`, encoded `/` or `\`, control characters, `: * ? " < > |`), `404` when the original is missing.
  In proxy mode only image paths are refused that way: `/`, directories and other non-image requests go to the
  origin unchanged.
- Other files under `root` are served as plain static files (local mode); hidden files are not served.
- `GET /_imagenext/health` → `200 ok`, or `503` with the reason (cache, state, records).

## Web server in front (local mode)

The server reads ANY file under `root` and has no access rules: the web server must refuse protected requests
BEFORE handing them over.

```nginx
# in server { }, next to root (root in server { }, not only in location / { }: FreeBSD's default nginx.conf)
location ~* \.(?:jpe?g|png|gif)$ {
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Accept $http_accept;
    proxy_intercept_errors on;
    error_page 502 504 = @imagenext_original;
}
location @imagenext_original { try_files $uri =404; }
# protected directories: location ^~ /members/ { ... } (a plain prefix location loses to the regex above)
```

```apache
# a2enmod rewrite proxy_http (RHEL: loaded). NEVER ProxyPass / <LocationMatch> ProxyPass: it skips <Directory> and
# .htaccess (Require, auth), so protected images would be served to anyone.
<Directory "/var/www/html">
    RewriteEngine On
    RewriteRule "\.(?i:jpe?g|png|gif)$" "http://127.0.0.1:8090%{REQUEST_URI}" [P]
</Directory>
```

A directory whose `.htaccess` has `RewriteEngine On` (WordPress) replaces these rules: Apache serves its images as
originals. If the document root's `.htaccess` has rewrite rules, put the two lines at its top instead.

## Pitfalls

- The service runs as the WEB SERVER's user (`www-data`, `apache`, FreeBSD `www`, Windows `LocalService`), never a
  dedicated user. That user must read `root`. RHEL with nginx: `systemctl edit imagenext-server` → `User=nginx`
  (otherwise `217/USER`; `check` reports a unit user that does not exist and prints the drop-in).
- FreeBSD: the rc.d script runs `daemon -f`, so `ssh host service imagenext_server start` returns.
- Windows service: restarted 3 times after a failure (recovery actions set by `service install`).
- Always the original? The proxy in front drops `Accept`, or the first request only started the conversion (ask again),
  or `disk.low`, or the image was not smaller by `min_saving` (`reason=rejected`).
- Behind a CDN the CDN must vary on `Accept`, and both `short_cache` and `long_cache` should be set.
- Changing conversion settings (`policy`, `webp.quality` …) resets the cache at the next start.
- `imagenext-batch reset` while the server runs is fine: within a second the server notices the replaced
  `settings` / `records/`, reopens them (log `store.reopen`) and converts again; no restart needed.
- `state.mismatch` (exit 2): the state directory belongs to another `cache_dir`; align `cache_dir` or use another `state_dir`.
- Logs: stderr (journald). FreeBSD `/var/log/imagenext-server.log`. A Windows service without `log.file` logs to
  `%ProgramData%\imagenext\imagenext-server.log`. Events: `convert.done`, `convert.failed`, `disk.low`,
  `origin.error` (proxy), `state.mismatch`, `start`, `stop`; `serve.decision` with `level = "debug"`.
- `imagenext-batch run --config /var/lib/imagenext/<site>/state/effective.toml` converts ahead of traffic with the
  server's exact settings (a separate package).

## Not recommended

Large servers, and sites where an unspecified number of people can upload images (social networks, forums, image hosting):
one 1-2 MB PNG can take about 2 GB of memory to convert within the default limits. Say so before proposing an installation there. For
uploads from a few known people: `exclude = ["uploads/**"]`. Details: https://www.imagenext.net/en/operations/security-notes
