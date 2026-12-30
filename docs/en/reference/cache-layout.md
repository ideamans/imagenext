---
title: Cache layout
description: "Where variants, marks, records, locks and logs are stored, and which user needs which permission."
---

# Cache layout

The layout is the contract between forms: a cache built by `imagenext-batch` is served unchanged by
nginx configuration, a module or a daemon.

Two directories: `cache_dir` holds what may be served, `state_dir` what never is. Only `cache_dir` may be inside
the document root, and only where the web server itself serves variants (the batch and PHP).

```text
<root>/img/photo.jpg                       original (never modified)

<cache_dir>/img/photo.jpg.webp             variants: the original's name + .webp / .avif
<cache_dir>/img/photo.jpg.avif.none        mark: this format was rejected, unsupported or failed (empty)

<state_dir>/settings                       cache layout version and the hash of the conversion settings
<state_dir>/effective.toml                 the settings in effect, written for the bundled converter and imagenext-batch
<state_dir>/records/data.mdb               records (LMDB, optional)
<state_dir>/records/lock.mdb               LMDB reader table
<state_dir>/worker.lock                    held while imagenext-batch run or imagenext-watch is working
<state_dir>/slots/<n>.lock                 one per conversion in progress (at most `jobs`)
<state_dir>/attempts/<hash>                a conversion that has started; left behind only when its process died
<state_dir>/restamp.lock                   held while a converter re-stamps the site after a deploy (modules, PHP)
<state_dir>/log/imagenext.log              PHP's log (other forms log elsewhere)
```

Nothing in `state_dir` is meant for clients: the records list every image with its size and times, the log holds
server paths, and the record database file is as large as its map (`records_map_size_mb`). Defaults per form:
[Configuration](./configuration#defaults-per-form); where the site directories are on each operating system
(`/var/lib/imagenext` on Linux, `/var/db/imagenext` on FreeBSD, …): [Per operating system](./configuration#per-operating-system).

## Paths

- The key of an original is its path relative to `root`, with `/` separators, as UTF-8. Originals whose
  names are not valid UTF-8 are skipped.
- Variants keep the original's extension, including its case (`a.JPG.webp`).
- `imagenext-server` in proxy mode only: a query becomes part of the path, `<path>{q}/<first 12 characters of the
  query>__<sha1 of the query>`. `{` and `}` cannot appear in normalized URL paths, so this never clashes
  with a real file.

## Permissions

The process that converts writes `cache_dir` and `state_dir`; who that is depends on the form.

| Form | Writes `cache_dir` and `state_dir` | Reads `cache_dir` |
|---|---|---|
| Watch, batch | the web server's user, which runs `imagenext-watch` and `imagenext-batch` by default ([the user that converts](./configuration#service-user)) | the same user: variants only |
| PHP | the PHP user (the bundled converter runs as that user) | Apache: variants |
| Apache / nginx modules | the web server user (the module and its bundled converter); `effective.toml` is owned by that user | the same user |
| imagenext-server | the web server's user, which runs `imagenext-server` by default | the same user |

Variants and marks carry the original's modification time; that is what keeps them fresh without records.
Every process that reads records also writes `<state_dir>/records/lock.mdb` (LMDB's reader table); a process that
cannot falls back to the files.
Group and modes of what is written are set by `group`, `file_mode` and `dir_mode` (variants `0644` and directories
`0755` by default; `state_dir` always `0660` / `2770`), independent of the umask: see
[Configuration](./configuration#permissions). The setgid bit of the state directories is best-effort: where the system
refuses it (AlmaLinux 10's `httpd.service` has `RestrictSUIDSGID=yes`), they are `0770`. Directories that already have
the right owner and mode are left alone. Only when another user converts is a shared group
(`group = "www-data"`) needed; `check --web-user www-data` verifies it.

## Locks

The locks are optimistic, for a simple converter: `worker.lock` and each slot are files created exclusively, holding
the PID and host of their holder.

- The holder refreshes the lock's time every minute (heartbeat), so a long run keeps its lock.
- A lock not refreshed for **5 minutes** is stale and is taken over; on the same host, a lock whose PID no longer
  exists is taken over at once. So is a lock dated more than 5 minutes in the future (the clock was set back after it
  was written). Taking one over logs `lock.stale` (warn).

In rare cases an image may be converted twice at the same time; that is harmless, because variants and records are
written to a temporary file and renamed into place.

## Moving or copying the cache

Variants are plain files: copy them with the records (`cache_dir` and `state_dir`), on the same
kind of local file system. Variants, marks and records hold the originals' modification times, so copy the
originals with their times (`rsync -a`), or reset and convert again.
