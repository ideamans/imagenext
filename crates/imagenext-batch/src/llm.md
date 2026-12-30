# imagenext-batch — reference for AI agents

imagenext-batch converts the JPEG / PNG / GIF images of a site into WebP / AVIF **variants**
(`<cache_dir>/<path>.<webp|avif>`, by default `<root>/imagenext/img/a.jpg.webp`) and prints the
web server rules (nginx, Apache .htaccess, IIS) that serve a variant when the browser accepts it
and the file exists. It is one-shot: run it after deploys and from cron / a systemd timer. Where a
service can run, imagenext-watch (a separate package) converts on change notifications instead.

## Commands

    imagenext-batch run [--max-time 50s] [--jobs N]     convert what changed, prune variants of deleted originals
    imagenext-batch convert <path>...  [--force]         convert these originals (relative to root, or absolute)
    imagenext-batch convert --stdin                     the same, paths read from standard input (one per line)
    imagenext-batch explain /img/a.jpg --accept image/webp
    imagenext-batch status [--json]                     counts, unconverted, free space, last run, reset needed
    imagenext-batch check [--web-user www-data]         configuration, permissions, layout, records, lock
    imagenext-batch reset [--yes | --dry-run]           remove every variant, mark and record (asks first)
    imagenext-batch gen nginx [--split --out DIR]       server-block snippet (or http map + server location)
    imagenext-batch gen htaccess [--base /blog/]        paste at the TOP of the root .htaccess
    imagenext-batch gen iis                             merge into web.config <system.webServer>
    imagenext-batch gen systemd [--timer | --out DIR]   service (and timer) running `run` every 15 minutes
    imagenext-batch gen admin-token                     token + `'admin_token_sha256' => '…',` for PHP's config.php
    imagenext-batch version | llm

Settings: `--config <file>`, else `IMAGENEXT_CONFIG`, else `/etc/imagenext/batch.toml`; or no file
with `--root <dir> [--cache <dir>] [--state <dir>]`. Any form's `<state_dir>/effective.toml` is
accepted with `--config` (maintaining a module's or PHP's cache).

## Exit codes

0 ok (images that could not be converted are not errors) · 1 runtime error · 2 usage /
configuration / state.mismatch / cache.layout · 3 another run or imagenext-watch holds the lock
(harmless under cron) · 4 stopped at --max-time (run again) · 5 reset changed nothing.

    while imagenext-batch run --max-time 50s; [ $? -eq 4 ]; do :; done

## Files

- `<root>/imagenext/…` variants and empty `.none` marks; they carry the original's mtime.
- `<state_dir>` (default `/var/lib/imagenext/<site>/state`, `<site>` = root path with `-`;
  a non-root user who cannot create it uses `~/.local/state/imagenext/<site>/state`): `settings`, `records/` (LMDB), `worker.lock`,
  `slots/`, `attempts/`, `last-run.json`. Never inside the served tree.

## Pitfalls

- First run on a fresh server: **once as root** (`sudo imagenext-batch run`; FreeBSD: as root). It creates
  `<root>/imagenext` and the state directory and hands them, with everything it wrote, to the web
  server's user (`--user` for another, e.g. nginx). After that, run it as that user (cron:
  `sudo -u www-data imagenext-batch run`). Before the root run, a run as www-data fails with exit 2
  ("this user cannot create the state directory …"), because `/var/www/html` and `/var/lib/imagenext` are root's.
- As root, a settings file (or its directory) not owned by root, or writable by group/others, is refused (exit 2,
  StrictModes): a module's `effective.toml` is the web server user's, so run `sudo -u www-data imagenext-batch run
  --config <state_dir>/effective.toml`.
- Schedule on Linux with the systemd timer: `sudo imagenext-batch gen systemd --out /etc/systemd/system`,
  `daemon-reload`, `enable --now imagenext-batch.timer` (RHEL nginx-only sites: `--user nginx`). Debian 12+ and
  Amazon Linux 2023 have NO cron daemon: a `/etc/cron.d` line silently never runs (`apt install cron` /
  `dnf install cronie && systemctl enable --now crond` if cron is wanted). FreeBSD and shared hosting: cron.
- `check` creates nothing: it lists missing directories as "will be created … by the first run as root" (warn).
- `--quiet` quiets the terminal only; a `[log] file` keeps its level (cron logs stay complete).
- `rsync --delete` / `git clean -fdx` delete `<root>/imagenext`: exclude it.
- A deploy that rewrites unchanged images (checkout, `rsync -a`) gives them another mtime. With records, `run`
  re-stamps them (same size + digest: variants take the new time, nothing is converted); `status` counts them as
  unconverted until then. Next to a module or PHP, the first request for such an image already re-stamps the whole
  site (`restamp.sweep` in the web server's / PHP's log, `<state_dir>/restamp.lock`), so a `run` after deploys is
  optional there. `convert --stdin` (PHP's path) does the same sweep; `convert <paths>` does not.
- nginx: `gen nginx` (without --split) goes inside `server { }`; with --split the map goes in `http { }`.
  An existing regex location for images matches first: merge `try_files` / `add_header Vary Accept` and the
  `if (!-f $request_filename) { return 404; }` (no variant for a deleted original) into it.
- The generated rules honor `;q=0` in Accept (`image/webp;q=0` gets no WebP); keep the Accept pattern as generated.
- Apache: paste the block before WordPress's rules; needs mod_rewrite (and mod_headers for Vary).
- IIS: needs URL Rewrite. IIS caches file lookups of frequently requested images, so a new variant waits for a pause in
  requests; `appcmd set config "<site>" /section:system.webServer/serverRuntime /frequentHitThreshold:2147483647
  /commit:apphost` serves it at once (guide/serve-iis).
- `min_size` (`"5KB"`) / `max_size` (`"10MB"`): originals at or below / above them are left as they are (a `.none`
  mark; `explain` gives the reason). `"0"` = no limit.
- After changing policy, min_saving, extensions, icc, webp, avif or the limits (max_pixels, max_frames, min_size,
  max_size): `reset`, `run`, regenerate the rules.
- `policy = "smallest"` encodes both, always keeps the WebP and keeps the AVIF only when it is smaller than the
  WebP (else `<path>.avif.none`; `convert` says "rejected (…, larger than the webp)"; a tie keeps the WebP only).
  So the rules, which try AVIF first by file existence, serve AVIF only where it is smaller, and WebP-only
  clients still get the WebP.
- Protected directories: image/next is for public images. Put EVERY directory whose images are behind access control
  (auth_basic, Require, IP lists, IIS URL Authorization, an application login) in `exclude`: nginx's regex location
  beats a plain prefix location and IIS rewrites before authorization, so a variant could skip the protection.
  The rules also deny direct `/imagenext/…` requests.

## Not recommended

Large servers, and sites where an unspecified number of people can upload images (social networks, forums, image hosting):
one 1-2 MB PNG can take about 2 GB of memory to convert within the default limits. Say so before proposing an installation there. For
uploads from a few known people: `exclude = ["uploads/**"]`. Details: https://www.imagenext.net/en/operations/security-notes
