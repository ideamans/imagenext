---
title: Logging
description: What image/next logs, in which format, where each form writes it, and what it deliberately does not log.
---

# Logging

Every form logs the same **events** with the same **fields**; only the destination differs. Requests
are already in your web server's access log, so image/next does not log them again by default; it adds
its decision to that log instead.

## Destinations

| Form | Default destination | Notes |
|---|---|---|
| `imagenext-batch` | stderr | command results go to stdout, logs to stderr |
| `imagenext-watch`, `imagenext-server` | stderr (journald under systemd; on FreeBSD the rc.d script writes it to `/var/log/imagenext-watch.log` / `imagenext-server.log`, rotated by `newsyslog`) | a Windows service has no stderr: set `file` |
| Apache / nginx modules and their converter | the web server's error log | levels mapped to Apache / nginx levels |
| PHP | `imagenext/.state/log/imagenext.log` (in the state directory) | rotated by image/next (no logrotate on shared hosting) |

```toml
[log]
level = "info"        # error | warn | info | debug
format = "text"       # text | json (JSON Lines)
file = ""             # empty: the form's default destination; or a path
max_size_mb = 10      # rotation of `file` (PHP, and when set)
keep = 5              # rotated files kept
```

This is the `[log]` table in TOML (watch, batch and the web server). The other forms write the same keys their own way
([Configuration](./configuration#how-each-form-writes-a-setting)): the Apache module with `ImageNextLog…` directives
(`ImageNextLogLevel debug`), the nginx module with a nested block (`log { level debug; }` inside `imagenext { }`),
PHP with a nested array (`'log' => ['level' => 'debug']`).

## Formats

`text`, for people:

```text
2026-11-29T10:12:03Z INFO  convert.done  img/photo.jpg webp=adopted 175094→28802 (-83.6%) 412ms notes=ExifDropped,IccKept
2026-11-29T10:12:04Z WARN  convert.failed img/broken.png webp=failed "decode failed: PNG: invalid signature"
```

One event is always one line: control characters in paths and messages (which come from requests and file names)
and bidirectional overrides are written escaped (`\n`, `\r`, `\t`, `\u{1b}`, `\u{202e}`), so a crafted file name or URL cannot forge a log line.

`json`, one object per line, for collectors:

```json
{"ts":"2026-11-29T10:12:03Z","level":"info","event":"convert.done","form":"batch","path":"img/photo.jpg","format":"webp","outcome":"adopted","bytes_before":175094,"bytes_after":28802,"ms":412,"notes":["ExifDropped","IccKept"]}
```

## Events

| Event | Level | When |
|---|---|---|
| `convert.done` | info | an original was converted (one line per format) |
| `convert.failed` | warn | the codec failed or the original could not be read; `given up: …` when the conversion ended with its process three times ([troubleshooting](../operations/troubleshooting#given-up)) |
| `convert.retry` | debug | a variant could not be replaced (Windows: IIS or antivirus holds it open); retried a few times over a few seconds, then `convert.failed` and left for the next request or inventory |
| `convert.changed` | info | the original changed during conversion; nothing recorded |
| `convert.unchanged` | debug | a deploy rewrote the original with the same contents: variants re-stamped, not converted ([records](./records#deploys)) |
| `restamp.sweep` | info | the modules' converter or PHP's found an original a deploy rewrote and re-stamped every other one in one pass (`restamped`, `unconverted`: those that need a conversion, `ms`) |
| `run.start`, `run.summary` | info | an `imagenext-batch run` or an `imagenext-watch` inventory began / ended (counts, bytes, duration, `incomplete`; `trigger`: `run`, `start`, `schedule`, `overflow`, `burst`) |
| `prune` | info | records and variants of a removed original were deleted |
| `config.stale` | warn | the cache was built with other conversion settings (logged at start; `imagenext-watch`, the modules' converter and PHP then reset the cache; PHP also logs here why a check failed, retried every 5 minutes) |
| `convert.spawn_failed` | error | PHP or a module could not start its bundled converter |
| `config.error` | error | PHP: `config.php` could not be read or holds an invalid setting; originals are served unchanged |
| `convert.busy` | debug | every conversion slot was busy; the image is converted on a later request |
| `store.error` | error | the record database failed; decisions fall back to the files |
| `cache.layout` | error | the cache has a layout this package does not know; originals are served and nothing is converted |
| `state.mismatch` | error | the state directory belongs to another cache directory; the package refuses to use it and says which settings to align |
| `disk.low` | warn | free space on the file system of `cache_dir` fell below `min_free`; conversions stop and originals are served (logged once) |
| `disk.ok` | info | free space is back above `min_free`; conversions resume |
| `lock.stale` | warn | a lock that was not refreshed for 5 minutes, or whose process no longer exists, was taken over ([Locks](./cache-layout#locks)) |
| `fs.error` | error | a variant could not be written or removed |
| `path.rejected` | debug | a request path was malformed (`..`, control characters) |
| `serve.decision` | debug | daemons only, one line per request (off unless `level = "debug"`) |
| `start`, `stop` | info | `imagenext-server` and `imagenext-watch` started / stopped (version, configuration file) |
| `watch.overflow` | warn | `imagenext-watch` lost change notifications; an inventory runs now |
| `watch.limit` | warn | `imagenext-watch` could not watch a directory (Linux: `fs.inotify.max_user_watches`); the inventories cover it |
| `watch.unsupported` | warn | the root's file system sends no change notifications (NFS, SMB); only the inventories run |

Repeated identical errors (for example a store error on every request) are logged once per minute with a
count, so a broken setup cannot flood the log.

## Fields

| Field | |
|---|---|
| `ts` | RFC 3339, UTC |
| `level`, `event`, `form` | `form`: `watch` (`imagenext-watch`), `batch`, `server`, `php`, `apache`, `nginx` |
| `path` | the original, relative to `root` |
| `format`, `outcome` | `webp` / `avif`; `adopted`, `rejected`, `unsupported`, `failed` |
| `bytes_before`, `bytes_after`, `ms` | sizes and conversion time |
| `reason` | `convert.done`: why a format is unsupported; with `smallest`, `larger than the webp` for an AVIF not kept |
| `notes` | see [Records and outcomes](./records#notes) |
| `error` | the error message |
| `request_id` | daemons: the incoming `X-Request-Id`, if any |

## The decision in the access log

Add image/next's decision to the access log you already have:

| Form | |
|---|---|
| nginx module | `$imagenext` (`variant-webp`, `variant-avif`, `original`, `original-converting`, `pass`) |
| Apache module | `%{IMAGENEXT}e` |
| Configuration only (nginx) | `$imagenext_webp` / `$imagenext_avif` show what the client accepts; whether a variant existed is `$uri` vs `$request_uri` |
| Daemons | the `X-Imagenext` response header when `debug_header = true` |

```nginx
log_format imagenext '$remote_addr "$request" $status $body_bytes_sent imagenext=$imagenext';
```

## Not logged

- Client IP addresses, user agents and cookies (the access log already has them, under your policy).
- Image contents and metadata values (EXIF, GPS).
