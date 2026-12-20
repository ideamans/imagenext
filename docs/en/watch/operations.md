---
title: "Operations"
description: "Running imagenext-watch: the service, permissions, inventories and load, change notifications on each system, deploys, disk space, monitoring, containers, settings changes, upgrades, removal and troubleshooting."
---

# Operations

## The service

The Linux and FreeBSD packages install the service, disabled; enable it once `watch.toml` is written. Neither the
package nor `service install` starts anything on its own.

```sh
sudo systemctl enable --now imagenext-watch          # Linux
```

```sh
sysrc imagenext_watch_enable=YES                     # FreeBSD
service imagenext_watch start
```

- **Linux**: the package installs `imagenext-watch.service` (the unit [`gen systemd`](./cli#gen-systemd) prints), run as
  the web server's user (`www-data`; `apache` on RHEL-compatible systems) with
  `ExecStart=/usr/bin/imagenext-watch --config /etc/imagenext/watch.toml`, `Nice=10`, `IOSchedulingClass=idle` and
  `Restart=on-failure`. Before the watcher starts, `ExecStartPre=+… prepare` creates `cache_dir` (`<root>/imagenext`)
  and the site's directory under `/var/lib/imagenext` as root and hands them to that user, so a document root owned by
  root needs nothing.
- **FreeBSD**: the package installs the rc.d script `/usr/local/etc/rc.d/imagenext_watch`, run as `www` through
  `daemon(8)`, logging to `/var/log/imagenext-watch.log`; variables and logs:
  [FreeBSD services](../reference/configuration#freebsd-services).
- **Windows**: the install script installs the program only. `service install` registers the `imagenext-watch`
  service, which runs as `LocalService` and is restarted if it fails. It creates `cache_dir` and the state directory
  (`%ProgramData%\imagenext\<site>\state`) and gives `LocalService` write access to them (the state directory's
  inherited permissions are replaced by SYSTEM, Administrators and `LocalService` only); `LocalService` also needs
  read access to the root (IIS sites under `C:\inetpub` have it through `Users`).
- **macOS**: no service; run `imagenext-watch` in the foreground to try it (FSEvents notifications work there too).

To run it as another user (nginx on a RHEL-compatible system, for example): [The user that
converts](../reference/configuration#service-user).

**Archives.** Without a package, `service install` writes the same unit (pointing at the binary's own path) or rc.d
script (and enables it with `sysrc`); `service uninstall` removes it and leaves the configuration, the cache and the
state directory. The checks, the plan and `--yes` / `--dry-run`:
[Commands that change the system](../reference/system-changes).

```sh
sudo imagenext-watch service install          # shows the plan, asks, checks, then acts
sudo systemctl enable --now imagenext-watch
```

```powershell
imagenext-watch service install --config C:\ProgramData\imagenext\watch.toml
Start-Service imagenext-watch
```

If you prefer to place the unit yourself (an archive install without `service install`), `imagenext-watch gen systemd`
prints it:

```sh
imagenext-watch gen systemd | sudo tee /etc/systemd/system/imagenext-watch.service
sudo systemctl daemon-reload
```

## Permissions

The service runs as the web server's user, writes `cache_dir` and the state directory and owns what it writes; the
web server reads the variants as its own files. Variants are written as `file_mode` (default `0644`) and directories
as `dir_mode` (default `0755`), whatever the umask. Nothing else is needed.

Only if you run the service as another user, set a shared `group` (setgid is then added to the cache directories) and,
if you like, stricter modes:

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-watch check --web-user www-data
```

`check --web-user` fails if the service user is not in `group` or the web server could not read the variants. The
state directory is always owner and group only (`0660` / `2770`). After changing these settings, restart the service:
its first inventory fixes the mode and group of existing files. See
[Permissions](../reference/configuration#permissions) and [Cache layout](../reference/cache-layout#permissions).

## Inventories

An inventory is a full pass over the root, the same as `imagenext-batch run`: it converts what is missing or out of
date and removes variants of originals that are gone. `imagenext-watch` runs one right after it starts, and then on
the `inventory` schedule:

| `inventory` | |
|---|---|
| `"0 3 * * *"` (default; FreeBSD: `"1h"`) | a cron expression with five fields (minute, hour, day of month, month, day of week), in the server's local time |
| `"@hourly"`, `"@daily"` | every hour, every day at midnight |
| `"4h"` | an interval ([duration](../reference/configuration#durations)) counted from the previous inventory |

There is nothing to add to cron. Keep the inventories: some changes never produce a notification.

- **Network file systems** (NFS, SMB) and some container bind mounts send no notifications for changes made on
  other machines. If the root is on one, `imagenext-watch` logs `watch.unsupported` at start and relies on the
  inventories.
- Notifications can be lost when very many files change at once. `imagenext-watch` then logs `watch.overflow` and
  runs an inventory at once.

An inventory compares each original's time with its variant and converts only what changed, so once the cache is
complete the inventory at start (after a reboot or an upgrade) is light.

An image converted while it was still being written is not a problem: when the write finishes its time changes, the
variant no longer matches, and it is converted again. `settle` (default `"2s"`) avoids most of those double
conversions.

## Load

The first inventory converts the whole site and can take hours on a large one. To keep the site responsive:

- keep `jobs = 1` on a small server (one image at a time);
- the unit runs the service with `Nice=10` and `IOSchedulingClass=idle`; keep them if you write your own unit;
- set `inventory` to an off-peak time (the default is 03:00).

See [Avoiding high load](../operations/#avoiding-high-load).

## Change notifications on each system

| | Mechanism | |
|---|---|---|
| Linux | inotify | one watch per directory, within a system limit ([below](#linux-the-watch-limit)) |
| FreeBSD | kqueue | directories only ([below](#freebsd-directories-only)) |
| macOS (testing, in the foreground) | FSEvents | one stream for the whole tree; scales to large trees |
| Windows | ReadDirectoryChangesW | one handle for the whole tree |

## Linux: the watch limit

inotify needs one watch per directory. `check` shows the number of directories under the root and the limit
(`fs.inotify.max_user_watches`). Directories beyond the limit are logged with `watch.limit` and covered only by
the inventories. To raise the limit:

```sh
echo 'fs.inotify.max_user_watches = 524288' | sudo tee /etc/sysctl.d/90-imagenext.conf
sudo sysctl --system
```

## FreeBSD: directories only {#freebsd-directories-only}

kqueue needs one open file descriptor per watched file, so `imagenext-watch` watches only the directories. New,
deleted and renamed files are noticed at once; an image **rewritten in place** under the same name is not, and is
picked up by the next inventory. That is why `inventory` defaults to `"1h"` on FreeBSD instead of daily. If your
images are always replaced by writing a new file and renaming it (as most uploads and deploy tools do), you can make
the inventories less frequent.

## Deploys

Nothing to do: a deploy arrives as a burst of notifications, which `imagenext-watch` handles as one inventory. To
force a full inventory now, restart the service.

::: warning Deploys that delete the cache
`rsync --delete`, `git clean -fdx` or a deploy that replaces the whole document root removes `<root>/imagenext`.
Exclude it (`rsync --exclude=/imagenext/`, `.gitignore` and `git clean -e imagenext`), or move `cache_dir` outside the
root ([nginx](../guide/serve-nginx), [Apache](../guide/serve-apache), [IIS](../guide/serve-iis)). If it is deleted
anyway, originals are served until it is rebuilt: `imagenext-watch` notices that `cache_dir` vanished and runs an
inventory at once.
:::

If `imagenext-batch` is also installed for the same site, it shares the state directory and its lock. While
`imagenext-watch` runs, a `run` from a deploy script or cron exits at once with code `3`; that is harmless and not
needed. Remove a [systemd timer or cron job](../batch/schedule) that ran the batch.

## Disk space

Before each image, and once a minute while idle, `imagenext-watch` checks the free space on the file system of
`cache_dir`. Below `min_free` (default `"1GB"`, a [size](../reference/configuration#sizes)) it stops converting and
logs `disk.low` once; originals are served meanwhile. When space is back it logs `disk.ok` and goes on. `status`
shows the free space and whether conversions are suspended.

## Logs and monitoring

`imagenext-watch` logs to stderr, which systemd keeps in journald; on FreeBSD the rc.d script writes it to
`/var/log/imagenext-watch.log`, rotated by `newsyslog` (`/usr/local/etc/newsyslog.conf.d/imagenext-watch.conf`, installed by the package). A Windows service has no stderr: set `log` → `file`
there (or anywhere you want a file). The `form` field of every event is `watch`; inventories are logged as `run.start` / `run.summary` with a
`trigger` (`start`, `schedule`, `overflow`, `burst`). Events and formats: [Logging](../reference/logging).

```sh
journalctl -u imagenext-watch -f
imagenext-watch status            # counts, savings, free space
```

There is no monitoring feature to set up. systemd restarts the service if it fails (`Restart=on-failure`), as
`daemon(8)` does on FreeBSD and the service's recovery actions on Windows. A service that keeps failing to start is
shown by `imagenext-watch status`. Watch the
log for `convert.failed`, `disk.low`, `watch.limit`, `watch.overflow` and `state.mismatch`. To script a check,
`imagenext-watch status --json` gives the time of the last inventory, failures, the number of unconverted images,
free space and whether conversions are suspended. See [Logs and monitoring](../operations/#logs-and-monitoring).

The cache and the state directory can always be rebuilt: leave them out of backups.

## Containers

`imagenext-watch` can run in a container next to the web server:

- bind-mount the document root. inotify works through bind mounts on Linux, but not through Docker Desktop's file
  sharing on macOS and Windows: there, only the inventories convert;
- run it as the UID that owns `cache_dir`;
- keep the state directory on a volume, so records and settings survive a new container;
- raise `fs.inotify.max_user_watches` on the host ([the watch limit](#linux-the-watch-limit)); containers share the
  host's limit.

## After changing settings

`imagenext-watch` reads `watch.toml` at start. Restart it after editing the file:

```sh
sudo systemctl restart imagenext-watch       # FreeBSD: service imagenext_watch restart
```

If you changed the [conversion settings](../reference/configuration#settings-that-require-a-reset), it logs
`config.stale` at start, rebuilds the cache (removes the variants made with the old settings) and converts everything
again in its first inventory; originals are served meanwhile. Regenerate the web server rules after changing `policy`,
`extensions` or `cache_dir`.

## Upgrades

```sh
sudo apt update && sudo apt upgrade     # or dnf upgrade
sudo systemctl restart imagenext-watch
```

```sh
pkg upgrade && service imagenext_watch restart     # FreeBSD
```

Existing variants stay valid. A release that changes the cache layout says so in its notes; see
[Upgrades and resets](../operations/upgrades).

## Removing

Remove in this order: the web server rules (then reload the web server), the service
(`systemctl disable --now imagenext-watch`, or on FreeBSD `service imagenext_watch stop` and
`sysrc -x imagenext_watch_enable`; then remove the package, or run `imagenext-watch service uninstall` for an archive
or on Windows), then `cache_dir` and the state directory. See [Removing](../guide/install#removing).

## Troubleshooting

| Symptom | Cause |
|---|---|
| exit code `2` at start | invalid `watch.toml` (`imagenext-watch check` says which key), no file, or `state.mismatch`: the state directory belongs to another `cache_dir`; align `cache_dir` (or `state_dir`) with the other package on this site |
| exit code `3` at start | another `imagenext-watch`, or a `run` of `imagenext-batch`, holds the lock of this site |
| an old image after replacing it | the service is not running (`systemctl status imagenext-watch`), or the root is on NFS / SMB (`watch.unsupported`): only the inventories convert |
| `watch.limit` in the log | Linux's watch limit is too low: see [the watch limit](#linux-the-watch-limit) |
| `Access denied` / `fs.error` | the service user cannot write `cache_dir` or the state directory; on RHEL with a moved `cache_dir` or `state_dir`, label it for SELinux ([SELinux denies access](../operations/troubleshooting#selinux-denies-access)) |
| the web server gets `403` for variants | `group` / `file_mode` do not let it read them: `imagenext-watch check --web-user www-data` ([Permissions](#permissions)) |
| `disk.low` in the log | less free space than `min_free`: originals are served until space is freed ([Disk space](#disk-space)) |
| originals served after a deploy | the deploy deleted `<root>/imagenext` ([Deploys](#deploys)) |
| always the original | the web server rules are missing or outdated: see [nginx](../guide/serve-nginx), [Apache](../guide/serve-apache), [IIS](../guide/serve-iis) |

More in the common [Troubleshooting](../operations/troubleshooting).
