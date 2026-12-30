# imagenext-watch — reference for AI agents

imagenext-watch is a service that converts a site's JPEG / PNG / GIF images into WebP / AVIF
**variants** (`<root>/imagenext/<path>.webp|.avif`) a few seconds after they change, removes the
variants of deleted images, and runs a full **inventory** right after start and on the
`inventory` schedule. The web server serves the variants with rules that `gen` prints
(nginx, Apache .htaccess, IIS) — the same rules as imagenext-batch.

## Commands

    imagenext-watch [--config FILE] [--jobs N]   run the watcher in the foreground (what the service runs)
    imagenext-watch check [--web-user www-data]  configuration, permissions, notifications, watch limit, records
    imagenext-watch status [--json]              running or not (restart loops, last failure), counts, free space
    imagenext-watch gen nginx|htaccess|iis       web server rules (nginx: inside server { }, or --split)
    imagenext-watch gen systemd [--user U]       the unit the Linux packages install
    imagenext-watch prepare [--user U]           (root) create <root>/imagenext and /var/lib/imagenext/<site> for the service user
    imagenext-watch service install|uninstall [--yes|--dry-run]   archives and Windows only
    imagenext-watch version | llm

The file is always required: `--config`, else `IMAGENEXT_CONFIG`, else `/etc/imagenext/watch.toml`
(FreeBSD `/usr/local/etc/imagenext/watch.toml`, Windows `%ProgramData%\imagenext\watch.toml`).

    root = "/var/www/html"
    policy = "webp"            # webp | avif | smallest (WebP kept, AVIF only where smaller)
    inventory = "0 3 * * *"    # cron (local time), @hourly, @daily, or "4h"; FreeBSD default "1h"
    settle = "2s"
    # min_size = "5KB"  max_size = "10MB"   originals outside are served as they are ("0" = no limit)

## Service

- Linux packages: `imagenext-watch.service` (disabled) → `sudo systemctl enable --now imagenext-watch`.
  Runs as www-data (RHEL: apache); other user: `systemctl edit imagenext-watch` with `User=`/`Group=`.
  `ExecStartPre=+… prepare` creates `cache_dir` (`<root>/imagenext`) and the state directory as root
  and hands them to that user, so a root-owned document root needs nothing. `check` as www-data before
  the first start reports them as "will be created when the service starts" (ok). To run the watcher in
  the foreground by hand before the service ever started: `sudo imagenext-watch prepare` first.
- `systemctl enable --now` returns 0 even if the watcher then fails: `imagenext-watch status` says
  "the watcher is not running" / "started N times in the last 10 minutes" with the last failure.
  On RHEL with nginx only, `User=apache` does not exist: `check` fails with the drop-in to write.
- FreeBSD: `sysrc imagenext_watch_enable=YES; service imagenext_watch start`; log /var/log/imagenext-watch.log
  (`daemon -f`: `ssh host service imagenext_watch start` returns).
- Windows: `imagenext-watch service install --config …` then `Start-Service imagenext-watch`
  (LocalService, restarted 3 times after a failure). It creates cache_dir and the state directory and grants
  LocalService modify access to them. Set `[log] file`, a service has no stderr.
  The install script puts the programs in `%ProgramFiles%\imagenext` (as administrator).
- macOS: foreground only.

## Exit codes

0 ok · 1 runtime error · 2 configuration (no file, bad key, state.mismatch) · 3 another watcher
or an imagenext-batch run holds the site's lock · 5 service install/uninstall changed nothing.

## Pitfalls

- `--quiet` quiets the terminal only; a `[log] file` keeps its level.
- Restart after editing watch.toml; changed conversion settings make it rebuild the cache itself.
- Regenerate the web server rules after changing policy, extensions or cache_dir.
- NFS / SMB roots send no notifications (`watch.unsupported`): only inventories convert.
- Linux: one inotify watch per directory (`watch.limit`): raise fs.inotify.max_user_watches.
- FreeBSD: directories only; an image rewritten in place waits for the next inventory.
- While watch runs, `imagenext-batch run` exits 3 at once: remove the batch's cron job / timer.
- Deploys with `rsync --delete` delete `<root>/imagenext`; watch notices and runs an inventory.

- Protected directories: put every directory whose images are behind access control in `exclude` (the generated
  rules may rewrite to a variant before the web server checks the protection: nginx regex locations, IIS).

## Not recommended

Large servers, and sites where an unspecified number of people can upload images (social networks, forums, image hosting):
one 1-2 MB PNG can take about 2 GB of memory to convert within the default limits. Say so before proposing an installation there. For
uploads from a few known people: `exclude = ["uploads/**"]`. Details: https://www.imagenext.net/en/operations/security-notes
