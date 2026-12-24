---
title: "Configuration"
description: "Every image/next setting, how each form writes it (TOML, Apache directives, an nginx block, a PHP array), and each form's defaults."
---

# Configuration

Every form understands the same settings, with the same names and values. Each form writes them the way its
host is configured, and has its own defaults and its own file:

| Form | Where the settings go | Written as |
|---|---|---|
| [Watch](../watch/) | `/etc/imagenext/watch.toml` | TOML |
| [Batch](../batch/) | `/etc/imagenext/batch.toml` | TOML |
| [Web server](../server/) | `/etc/imagenext/server.toml` | TOML |
| [PHP](../php/) | `imagenext/config.php` | a PHP array |
| [Apache module](../apache-module/) | the server, virtual host or `.htaccess` | `ImageNext…` directives |
| [nginx module](../nginx-module/) | the `server` block | an `imagenext { }` block |

A file written for one form is not meant for another: the defaults differ (where variants and state go, where the
root comes from), so copy the values, not the file. Unknown settings are errors in every form, so typos do not go
unnoticed.

## How each form writes a setting

One rule maps a setting to every syntax. Most settings are plain keys; `webp`, `avif` and `log` group a few keys
whose names would be unclear alone.

| Setting | TOML | Apache | nginx | PHP |
|---|---|---|---|---|
| `policy` | `policy = "webp"` | `ImageNextPolicy webp` | `policy webp;` | `'policy' => 'webp',` |
| `exclude` | `exclude = ["raw/**", "tmp/**"]` | `ImageNextExclude raw/** tmp/**` | `exclude raw/** tmp/**;` | `'exclude' => ['raw/**', 'tmp/**'],` |
| `short_cache` | `short_cache = "5s"` | `ImageNextShortCache 5s` | `short_cache 5s;` | `'short_cache' => '5s',` |
| `webp` → `quality` | `[webp]`<br>`quality = 80` | `ImageNextWebpQuality 80` | `webp { quality 80; }` | `'webp' => ['quality' => 80],` |
| `file_mode` | `file_mode = "0640"` | `ImageNextFileMode 0640` | `file_mode 0640;` | `'file_mode' => '0640',` |
| `min_free` | `min_free = "1GB"` | `ImageNextMinFree 1GB` | `min_free 1GB;` | `'min_free' => '1GB',` |

- **Apache**: `ImageNext` followed by the setting's words in CamelCase (`cache_dir` → `ImageNextCacheDir`,
  `webp` → `quality` → `ImageNextWebpQuality`). Directive names are case-insensitive.
- **nginx**: the key inside `imagenext { }`; groups are nested blocks.
- **Values** are the same everywhere: [durations](#durations) such as `5s`, [sizes](#sizes) such as `1GB`, the
  choices listed below, lists separated by spaces in Apache and nginx. Write modes as octal strings (`"0640"`) in TOML
  and PHP.

## Paths

| Key | Default | |
|---|---|---|
| `root` | [per form](#defaults-per-form) | Document root holding the originals. |
| `cache_dir` | per form | Variants and marks: the only files a web server may serve. Must not be `root` or a parent of it. Local file system. |
| `state_dir` | per form | Everything that is never served: conversion settings, records, locks, the PHP log, and `effective.toml`. Keep it outside the document root. |

`cache_dir` and `state_dir` are never converted or cleaned when they lie inside `root`. Apache accepts paths only in the
server and virtual host configuration, not in `.htaccess`.

## Permissions

Files and directories image/next writes are owned by the user that runs the conversion. By default that is the
[web server's user](#service-user), which can read them as they are: you need these keys only when another user
converts (for example a deploy user running `imagenext-batch`). They set the group and modes:

| Key | Default | |
|---|---|---|
| `group` | none (inherit) | Group of what is written: a group the converting user belongs to. Unset: the parent directory's group if it has the setgid bit, otherwise the user's primary group. |
| `file_mode` | `"0644"` | Variants and marks in `cache_dir`. |
| `dir_mode` | `"0755"` | Directories created in `cache_dir`. With `group` set, the setgid bit is added. |

- The mode and group are set on the temporary file before it is renamed into place, so the result never depends on the
  umask (cron, systemd and shells set different ones).
- `state_dir` ignores `file_mode` and `dir_mode`: it is always owner and group only (files `0660`, directories `2770`),
  with the same `group`, because several packages, possibly run by different users, share a site's state.
- `check --web-user www-data` verifies that the web server can read the variants with these settings; a `group` the
  user is not in, or a `file_mode` the web server cannot read, is an error.
- After a change, the next `run` or inventory fixes existing files whose mode or group differ.
- Apache accepts them only in the server and virtual host configuration (`ImageNextGroup`, `ImageNextFileMode`,
  `ImageNextDirMode`).
- Windows ignores them (files inherit the directory's ACL); `check` says so.

Example, when another user converts and the web server reads through its group only:

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

Who needs which access per form: [Cache layout](./cache-layout#permissions).

## Defaults per form

Directories belong to a **site**, not to a package. `<site>` is the root's path with its separators replaced by `-`
(`/var/www/html` → `var-www-html`; in proxy mode, the origin's host). Every package that works on the same site uses the
same state directory by default (`/var/lib/imagenext/<site>/state` on Linux), so they share its locks, records and settings: an
`imagenext-batch run` does not wait but exits with code `3` while `imagenext-watch` or another run is working.
Set `cache_dir` and `state_dir` to choose other places. The table uses the Linux paths; on other systems,
`/var/lib/imagenext` is the site directory of [that operating system](#per-operating-system).

| Form | `root` | `cache_dir` | `state_dir` |
|---|---|---|---|
| Watch | required | `<root>/imagenext` (your web server serves the variants) | `/var/lib/imagenext/<site>/state` |
| Batch | required (or `--root`) | `<root>/imagenext` (your web server serves the variants) | `/var/lib/imagenext/<site>/state` |
| Web server, local mode | required | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| Web server, proxy mode | `/var/lib/imagenext/<site>/originals` (`<site>` = the origin's host) | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| PHP | the directory above `imagenext/` | `imagenext/cache` (Apache serves the variants with `'serve' => 'direct'`) | `imagenext/.state` (denied by `imagenext/.htaccess`) |
| Apache module | the virtual host's `DocumentRoot` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| nginx module | the `server`'s `root` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |

- The packages create the site directory (`/var/lib/imagenext` on Linux, owned by root). A site's directory is created with root privileges the
  first time it is needed and handed to the user that converts ([the web server's user](#service-user)): by a module
  at start-up, by the unit or rc.d script of imagenext-watch and imagenext-server before the program starts, by
  `service install`, or by `imagenext-batch` run as root.
- `imagenext-batch` run by a user who cannot create it uses `~/.local/state/imagenext/<site>/state` instead; `check`
  shows which.
- `<state_dir>/settings` records the cache directory it belongs to. A package whose `cache_dir` differs refuses that
  state directory (exit code `2`, log event `state.mismatch`) instead of mixing two caches' records: align `cache_dir`,
  or use the other package's `effective.toml`.
- Only watch, batch and PHP keep anything in the document root, and only because the web server serves the variants
  itself there.

### Per operating system {#per-operating-system}

Paths in this manual are those of Linux. On the other systems, read them as follows:

| | Linux | FreeBSD | macOS (Homebrew; testing only) | Windows |
|---|---|---|---|---|
| Programs | `/usr/bin` | `/usr/local/bin` | `$(brew --prefix)/bin` (`/opt/homebrew/bin`) | `%ProgramFiles%\imagenext` |
| Bundled converter of the modules | `/usr/libexec/imagenext` | `/usr/local/libexec/imagenext` | — | — |
| Configuration (`watch.toml`, `batch.toml`, `server.toml`) | `/etc/imagenext` | `/usr/local/etc/imagenext` (the package installs `watch.toml.sample` and `server.toml.sample`: copy them to `.toml`) | `$(brew --prefix)/etc/imagenext` | `%ProgramData%\imagenext` |
| Site directories (`<site>/state`; `<site>/cache` of the server and the modules) | `/var/lib/imagenext` | `/var/db/imagenext` | `$(brew --prefix)/var/imagenext` | `%ProgramData%\imagenext` |
| [User](#service-user) of watch, batch and the server | the web server's: `www-data` (Debian, Ubuntu), `apache` (RHEL-compatible) | `www` | the user who runs it | `LocalService` |
| Service of watch and the server | systemd units `imagenext-watch.service`, `imagenext-server.service`, installed by the packages, disabled | rc.d scripts `/usr/local/etc/rc.d/imagenext_watch`, `imagenext_server`, installed by the packages, disabled | none: run in the foreground | Windows services, registered with `service install` |
| Logs of watch and the server | journald | `/var/log/imagenext-watch.log`, `/var/log/imagenext-server.log`, rotated by `newsyslog` | the terminal (stderr) | the `file` you set ([Logging](./logging)) |

macOS is for development and testing: the Homebrew tap installs the programs to try them locally, but there is no
service and no module, and it is not supported in production ([Support policy](../project/support)).

`imagenext-batch` has no service on any system: run it from cron, a deploy hook or a scheduled task.

`service install` / `service uninstall` register the service only where no package did: archives and the install
script on Linux and FreeBSD, and Windows (whose package managers install the program, not a service). They write the
same unit or rc.d script the package ships ([Commands that change the system](./system-changes)).
Archives extracted by hand and the install script put the programs where you choose; the other rows stay the same.

#### The user that converts {#service-user}

image/next runs as the **web server's user**, the one Apache runs as and that usually owns the content: the variants
it writes are then readable by the web server without further settings, and the site's directory
(`/var/lib/imagenext/<site>/`) is handed to that user. There is no dedicated `imagenext` user. This applies to the
units of `imagenext-watch` and `imagenext-server` (and what `gen systemd` prints), and to `imagenext-batch` run from
cron (`sudo -u www-data imagenext-batch run …`, or the `www-data` crontab).

If your site is served by another user, nginx on a RHEL-compatible system for example, change it:

```sh
sudo systemctl edit imagenext-watch     # Linux: a drop-in
```

```ini
[Service]
User=nginx
Group=nginx
```

On FreeBSD, set `sysrc imagenext_watch_user=<user>` (`imagenext_server_user` for the server). `group`, `file_mode` and
`dir_mode` ([Permissions](#permissions)) are needed only when a user other than the web server's converts.

#### FreeBSD services {#freebsd-services}

The packages `imagenext-watch` and `imagenext-server` install their rc.d scripts, disabled until enabled in
`rc.conf`, as the `apache24` port does:

```sh
cp /usr/local/etc/imagenext/watch.toml.sample /usr/local/etc/imagenext/watch.toml   # then edit it
sysrc imagenext_watch_enable=YES
service imagenext_watch start
```

| `rc.conf` variable | Default |
|---|---|
| `imagenext_watch_enable` | `NO` |
| `imagenext_watch_config` | `/usr/local/etc/imagenext/watch.toml` |
| `imagenext_watch_user` | `www` |
| `imagenext_watch_flags` | empty (extra command-line options) |

The server has the same variables with `imagenext_server_` (config `/usr/local/etc/imagenext/server.toml`). The script
creates the site's directory under `/var/db/imagenext` as root, then starts the program as that user through
`daemon(8)`: `-r` restarts it when it exits abnormally (as `Restart=on-failure` does under systemd), and `-P` writes
the pid file to `/var/run`. `daemon(8)` stays root and runs only the program as that user (`-u`), so the pid file
is root's and the web server's user cannot point `service stop` at another process. Logs go to `/var/log/imagenext-watch.log` and `/var/log/imagenext-server.log` (as the
`apache24` port writes `/var/log/httpd-*.log`), rotated by `newsyslog` with
`imagenext-watch.conf` and `imagenext-server.conf` in `/usr/local/etc/newsyslog.conf.d/`, which the packages install. `pkg` keeps a `.toml` you edited when it
upgrades.

In a jail, install and run image/next inside the jail that runs the web server. Watching a jail's files from the host
is not supported.

## Where watch, batch and the server read their file {#where-the-batch-and-the-server-read-their-file}

1. `--config <path>`
2. the `IMAGENEXT_CONFIG` environment variable
3. `/etc/imagenext/watch.toml`, `/etc/imagenext/batch.toml` or `/etc/imagenext/server.toml` (other systems: the
   configuration directory [of that system](#per-operating-system), such as `%ProgramData%\imagenext\…` on Windows)

Relative paths inside the file are resolved against the file's directory.

`imagenext-batch` can also run without a file: `--root <dir>` (and optionally `--cache <dir>` and `--state <dir>`)
replaces the file, and every other setting takes its default. This suits a quick start or a cron line.
`imagenext-watch` always needs its file.

## How the settings reach the converter

Each form reads its own syntax and hands the settings to the shared core. Apache and nginx are linked with it and
pass them directly; the core checks them (errors appear in `apachectl configtest` / `nginx -t`) and writes the settings
in effect, with every default filled in, to `<state_dir>/effective.toml`:

- at start-up and on every reload (the modules and the web server), so the file exists before the first conversion;
- before starting the bundled converter, whenever the settings differ from the file. This covers Apache settings in
  `.htaccess`, which are read per request, and PHP, which compares `config.php` with the file.

The bundled converter reads that file, and so can [`imagenext-batch`](../batch/cli) when it maintains another form's
cache, with that form's settings and directories:

```sh
imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

## Durations

Settings that take a length of time (`short_cache`, `long_cache`, `revalidate`, `error_cache`, `origin_timeout`,
`settle`, an interval `inventory`) and the `--max-time` option accept a unit. A value without a unit is in seconds.

| Unit | Meaning | Example |
|---|---|---|
| `s` | seconds | `"5s"` |
| `m` | minutes | `"5m"` |
| `h` | hours | `"2h"` |
| `d` | days | `"1d"` |
| (none) | seconds | `300`, `"300"` |

Units can be combined: `"1h30m"`. In TOML a value with a unit is a string (`"2h"`); one without may be a number
(`300`) or a string. Negative values, fractions, unknown units and values over 100 years (`"36500d"`) are errors.

## Sizes

`min_free`, `min_size` and `max_size` take a size with a unit: `KB`, `MB` or `GB`, counted in 1024s (`"1GB"` = 1024 MB). `"0"` disables the check.
Negative values, fractions and unknown units are errors.

## Conversion

| Key | Default | |
|---|---|---|
| `policy` | `"webp"` | `webp`, `avif` or `smallest` (both encoded; the WebP kept, the AVIF only where smaller). See [Conversion policies](../guide/policies). |
| `min_saving` | `0.05` | Adopt a variant only if at least this much smaller than the original. |
| `extensions` | `["jpg", "jpeg", "png", "gif"]` | Inputs, case-insensitive. Also accepted: `jpe`, `jfif`. The modules handle only requests for these extensions. |
| `exclude` | `[]` | Globs relative to `root` never converted, e.g. `"uploads/raw/**"` ([keeping images as they are](#keep-as-is)). Case-sensitive on Linux and FreeBSD, not on Windows and macOS (as their file systems). |
| `icc` | `"keep"` | `keep` embeds RGB ICC profiles; `convert-to-srgb` bakes them into sRGB pixels. |
| `webp` → `quality` | `80` | `cwebp -q` for JPEG, and for PNG with `lossless_png = false`. GIF is always lossless. |
| `webp` → `lossless_png` | `true` | Encode PNG losslessly (`cwebp -lossless`). `false`: lossy with `quality`, smaller for photo-like PNGs. |
| `avif` → `preset` | `"balanced"` | `balanced`, `compact` (slowest, smallest) or `fast`. |
| `avif` → `quality` | `60` | `avifenc -q`. |
| `avif` → `threads` | `0` | AVIF encoder threads per image; `0` = preset default. |

Hidden files and directories (a segment starting with `.`) are never converted.

## Limits

| Key | Default | |
|---|---|---|
| `max_pixels` | `50000000` | Larger images are not converted (decompression bombs). |
| `max_frames` | `10000` | GIF frames. In all, frames × screen may not exceed 20 × `max_pixels`. |
| `min_size` | `"5KB"` | Originals of this size or smaller are served as they are, not converted (little to gain). `"0"`: no lower limit. |
| `max_size` | `"10MB"` | Larger originals are served as they are, not converted. `"0"`: no upper limit (server proxy mode still stores copies only up to 64MB). |
| `compare_inode` | `false` | Also compare inode and device to tell whether an original changed. Catches files replaced with the same size and time, but moving the site to another disk converts everything again. Not on Windows. |

## Records

| Key | Default | |
|---|---|---|
| `records` | `"auto"` | `auto`: use the record database where it can be opened, and fall back to the files when it cannot. `off`: files only. See [files first, records on top](../guide/how-it-works#freshness). Not used by PHP. |
| `records_map_size_mb` | `1024` (Windows `64`) | Initial size of the record database; it grows on demand. |
| `records_max_readers` | `1022` | Processes reading at the same time (Apache children, nginx workers). |

## Caching headers

How long browsers and CDNs may keep a response (`Cache-Control: public, max-age=<n>`, with `<n>` in seconds). Used by every form
that answers requests itself: Web server, PHP, Apache and nginx modules. The batch leaves caching headers to your
web server. Unset (the default), no `Cache-Control` is sent; set both when a CDN or a caching proxy sits in front
([HTTP responses](./http#caching-headers)).

| Key | Default | |
|---|---|---|
| `short_cache` | none | **Short cache**: an original served while its variant is being made. Clients come back soon and get the variant. Typical: `"5s"`. |
| `long_cache` | none | **Long cache**: variants, and originals that stay as they are (the client does not accept the formats, or the image is not converted). Typical: `"1d"`. |

## Work

| Key | Default | |
|---|---|---|
| `jobs` | `1` | Images converted in parallel. Keep `1` on small servers. |
| `min_free` | `"1GB"` | Stop converting while free space on the file system of `cache_dir` is below this ([size](#sizes); `"0"` disables). See below. |
| `debug_header` | `false` | Web server and modules: send `X-Imagenext` with the decision. |

While free space is below `min_free`, nothing is converted and originals are served; the log says `disk.low` once
(warn) and `disk.ok` when space is back. The check is cheap and is not made per request:

- the converter (watch, batch, and every form's bundled converter) checks before it starts each image;
- `imagenext-watch` also checks once a minute while idle; `imagenext-batch` at start and between images;
- the modules and `imagenext-server` check once every 100 image requests and start no conversion while space is low;
- PHP checks before it starts its converter.

`status` shows the free space and whether conversions are suspended.

## Logging

| Key | Default | |
|---|---|---|
| `log` → `level` | `"info"` | `error`, `warn`, `info` or `debug`. |
| `log` → `format` | `"text"` | `text` or `json` (JSON Lines). |
| `log` → `file` | `""` | Empty: the form's default destination. See [Logging](./logging). |
| `log` → `max_size_mb` | `10` | Rotate `file` at this size. |
| `log` → `keep` | `5` | Rotated files kept. |

## Form-specific settings

Read only by one form; each is explained in that form's documentation.

| Form | Keys |
|---|---|
| Watch | `inventory` (a cron expression, `@hourly` / `@daily`, or an interval such as `"4h"`; default `"0 3 * * *"`, on FreeBSD `"1h"`), `settle` (default `"2s"`) ([Getting started](../watch/get-started)) |
| Web server | `listen`, `origin`, `origin_host`, `origin_timeout`, `error_cache`, `revalidate` ([Configuration](../server/configuration)) |
| PHP | `admin_token_sha256`, `background`, `serve` (`php` or `direct`) ([Configuration](../php/configuration)) |
| Apache module | `ImageNext On\|Off` ([Configuration](../apache-module/configuration)) |
| nginx module | `imagenext off;` in a `location` ([Configuration](../nginx-module/configuration)) |

## Settings that require a reset

The conversion settings (`policy`, `min_saving`, `extensions`, `icc`, `webp`, `avif` except `threads`) and the limits change
conversion results. After changing them, `imagenext-batch check` reports that the cache was built with other settings; run
`imagenext-batch reset` and convert again. imagenext-watch, imagenext-server and the modules' converter reset the cache
themselves (`config.stale`); meanwhile existing variants are still served and requests ask for a conversion
([The serve decision](../guide/how-it-works#the-serve-decision)). PHP resets and rebuilds it too, serving originals
until each image is converted again ([PHP: Changing settings](../php/configuration#changing-settings)). Other settings take effect immediately.

## Keeping some images as they are {#keep-as-is}

Images that must reach readers byte for byte (a page comparing formats or qualities, a download of the original
photo) go in `exclude`; their requests then always get the original. Two ways that work well together:

- **A naming convention for new images:** `exclude = ["*.raw.*"]` keeps every `name.raw.jpg` anywhere under the
  root as it is (`*` also matches `/`). Authors opt out by naming the file, with no settings change.
- **A list for images already published**, whose URLs should not change: their paths relative to `root`. Escape
  `[`, `]`, `{`, `}`, `*` and `?` in names with brackets (`"a[[]1].jpg"` for `a[1].jpg`).

A pattern that cannot be parsed is a configuration error (`check` exits `2`), never silently ignored. Variants made
before an image was excluded are removed by the next run or inventory (`prune`); until then rules that serve
variants by existence may still send them.

## Full example

The same settings in each syntax.

::: code-group

```toml [batch.toml]
root = "/var/www/html"
policy = "webp"
min_saving = 0.05
exclude = ["private/**"]
jobs = 1

[webp]
quality = 80
```

```apache [Apache]
<VirtualHost *:443>
    DocumentRoot /var/www/html
    ImageNext            On
    ImageNextPolicy      webp
    ImageNextMinSaving   0.05
    ImageNextExclude     private/**
    ImageNextShortCache  5s
    ImageNextLongCache   1d
    ImageNextWebpQuality 80
</VirtualHost>
```

```nginx [nginx]
server {
    root /var/www/html;

    imagenext {
        policy      webp;
        min_saving  0.05;
        exclude     private/**;
        short_cache 5s;
        long_cache  1d;
        webp {
            quality 80;
        }
    }
}
```

```php [config.php]
<?php
return [
    'policy'      => 'webp',
    'min_saving'  => 0.05,
    'exclude'     => ['private/**'],
    'short_cache' => '5s',
    'long_cache'  => '1d',
    'webp'        => ['quality' => 80],
];
```

:::
