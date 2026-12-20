---
title: "Configuration"
description: "The imagenext block of ngx_imagenext, where it may be written, and which requests the module handles."
---

# Configuration

The nginx module is configured with an `imagenext { }` block in a `server`. There is no separate configuration file:
nginx's own configuration holds everything.

## The imagenext block

```nginx
server {
    listen 443 ssl;
    server_name example.com;
    root /var/www/html;

    imagenext {
        policy      smallest;
        exclude     private/** tmp/**;
        short_cache 5s;
        long_cache  1d;
        webp {
            quality 80;
        }
    }

    location /downloads/ {
        imagenext off;
    }
}
```

- An empty block, `imagenext { }`, enables the module for the server with every default.
- Inside the block, settings are written without a prefix, one per line, ending in `;`. Groups are nested blocks:
  `webp { }`, `avif { }`, `log { }`. Lists are separated by spaces. Every setting, its values and its default:
  [Configuration](../reference/configuration).
- `debug_header on;` sends `X-Imagenext` with the decision.
- Unknown settings and bad values are errors: `nginx -t` reports them.

| Directive | Context | |
|---|---|---|
| `imagenext { … }` | `server` | Enable the module for this server, with its settings. |
| `imagenext off;` | `location` | Disable it for this location. |

Neither may be written in `http` or anywhere else.

## Paths

| Key | Default |
|---|---|
| `root` | the `server`'s `root` |
| `cache_dir` | `/var/lib/imagenext/<site>/cache` |
| `state_dir` | `/var/lib/imagenext/<site>/state` |

`group`, `file_mode` and `dir_mode` set the group and modes of what the converter writes (default: the group is inherited from the parent directory, usually the nginx user's
group; `0644`, `0755`; [Permissions](../reference/configuration#permissions)).

- If the server has no `root` of its own (only roots inside locations), the block must contain `root`; `nginx -t`
  says so.
- `<site>` is the root's path with `/` replaced by `-` (`/var/www/html` → `var-www-html`), so each server gets its
  own directories. The package creates `/var/lib/imagenext`; the
  master process creates the site's directory with root privileges at start-up and hands it to the nginx user.
  See [Defaults per form](../reference/configuration#defaults-per-form) (these are the Linux paths; FreeBSD uses
  `/var/db/imagenext`: [per operating system](../reference/configuration#per-operating-system)).
- The state directory belongs to the site, not to the module: every image/next package on the same site uses the
  same one, so an `imagenext-batch` alongside works under the same locks and records. A state directory records the
  `cache_dir` it belongs to; the module refuses one bound to another cache directory (`state.mismatch` in the error
  log) and says which settings to align.

The module passes the settings to the shared core, which writes them to `<state_dir>/effective.toml` at start-up, on every reload and, when they
changed, before starting the converter. The bundled converter (`/usr/libexec/imagenext/nginx/imagenext-convert`) reads that file, and so can
[imagenext-batch](./operations#with-imagenext-batch) (`imagenext-batch run --config …/state/effective.toml`). See
[How the settings reach the converter](../reference/configuration#how-the-settings-reach-the-converter).

## Which requests it handles

The module touches only image requests. A request is handled when all of these hold:

- the path ends in one of `extensions` (default `jpg`, `jpeg`, `png`, `gif`; case-insensitive; the query string is
  ignored),
- the method is `GET` or `HEAD`,
- nginx serves it as a static file: its location has no `proxy_pass`, `fastcgi_pass` or other handler.

The module follows symbolic links and does not apply `disable_symlinks`: an image reached through a link that nginx
refuses (`403`) is still converted, and its variant is served on the next requests. Only links that resolve inside
the root are converted at all. Where `disable_symlinks` matters (`if_not_owner` on shared hosts), put those paths in
`exclude` or turn the module off there (`imagenext off;` in that `location`).

Every other request passes after one comparison of its extension: no `stat`, no added headers. For a handled
request, the decision only `stat`s files and, where records are used, reads one; it adds no measurable latency.

## Records and nginx workers

`records_max_readers` (default `1022`) must be at least the number of nginx processes that read at the same time;
otherwise the extra processes decide from the files alone, which is correct but slower. See
[Records](../reference/configuration#records).

## The decision in the access log

`$imagenext` holds `variant-webp`, `variant-avif`, `original`, `original-converting` or `pass`:

```nginx
log_format imagenext '$remote_addr "$request" $status $body_bytes_sent imagenext=$imagenext';
```

Dynamic modules must match the exact nginx build: packages exist for the nginx.org stable and mainline
repositories and for each supported distribution's nginx.
