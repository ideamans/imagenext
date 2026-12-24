---
title: "Operations"
description: "Running ngx_imagenext: the bundled converter, disk space, permissions, SELinux, logs, reloads, upgrades, removal and troubleshooting."
---

# Operations

## Conversion

- After sending an original, the module starts the bundled converter
  (`/usr/libexec/imagenext/nginx/imagenext-convert`) for that image. It converts at low priority (`nice 10`) and
  exits. At most `jobs` run at the same time and an image is normally not converted twice at once ([locks](../reference/cache-layout#locks)); when every
  slot is busy nothing is started, and a later request for the image tries again. A slot whose converter died is
  taken over once it has not been refreshed for 5 minutes, or at once when its process is gone.
- **After a deploy** that rewrote the images without changing them (a checkout, `rsync -a`), the first request for
  one of them starts the converter even when every slot is busy: it re-stamps that image and every other image the
  deploy rewrote in one pass, without converting and without a slot (`restamp.sweep` in the log;
  [deploys](../reference/records#deploys)). The site is served as before within seconds.
- The converter reads the server's settings from `<state_dir>/effective.toml`, which the module writes at start-up, on every reload and, when the
  settings changed, before starting the converter.
- The converter is a separate process, started with `fork` + `exec` and detached: restarting or reloading
  nginx does not interrupt it, and a failing conversion never affects nginx.
- An interrupted conversion leaves nothing behind (variants are written atomically); the next request starts it
  again.
- After you change conversion settings (`policy`, `min_saving`, `extensions`, `icc`, `webp`, `avif`, the limits;
  see [Settings that require a reset](../reference/configuration#settings-that-require-a-reset)), the converter
  notices that the cache was built with other settings (`config.stale`), deletes the variants and converts again as
  images are requested.

## Disk space

Once every 100 image requests the module checks the free space on the file system of `cache_dir`. Below `min_free`
(default `1GB`, a [size](../reference/configuration#sizes)) it starts no converter and logs `disk.low` once; originals
and existing variants are still served. `disk.ok` is logged when space is back.

## Deleted originals

The module does not follow deletions. A deleted original's variant and record stay on disk, but they are never
served: the module checks the original first, and nginx answers 404 as usual. To reclaim the space, run
`imagenext-batch run` now and then ([With imagenext-batch](#with-imagenext-batch)).

## With imagenext-batch

The module works on its own. Installing [imagenext-batch](../batch/) next to it adds:

| Command | |
|---|---|
| `run` | convert every image ahead of traffic, and remove variants of deleted originals |
| `status`, `explain` | counts and savings; why an image is served as it is |
| `check --web-user nginx` | verify the configuration and permissions |
| `reset` | delete everything image/next wrote |

Point it at the `effective.toml` the module wrote for the server, so it uses the same settings and directories, and
run it as the nginx user, which owns them:

```sh
sudo -u nginx imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

Do not write a separate `batch.toml` for the module's cache: its defaults differ from the module's.

## Permissions

The nginx user owns the cache and state directories (the master process creates them with root privileges at
start-up and hands them to it): the module reads them, the converter writes the variants and the records. Since nginx reads what its
own user wrote, the default modes need no change. See [Cache layout](../reference/cache-layout#permissions).

## SELinux

On RHEL-compatible systems the package installs an SELinux policy module: it labels `/var/lib/imagenext`, lets nginx
write there and start the bundled converter. If you move `cache_dir` or `state_dir` elsewhere, label that directory:

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`imagenext-batch check` reports SELinux denials as the likely cause. See
[Installation](../guide/install#selinux).

## Logs

The module and the converter write to the nginx error log. The module's lines go through nginx, which keeps only
those at or above the `error_log` level: the distributions' default (`error`) hides `disk.low` and other warnings, so
set `error_log /var/log/nginx/error.log warn;` to see them. A broken store makes every request fall back to the
original, logged once per minute as `store.error`. Look for `convert.failed`, `disk.low`, `store.error` and
`state.mismatch`. Events: [Logging](../reference/logging). The cache and state directories can be rebuilt: leave them
out of backups ([Backups](../operations/#backups)).

## Reloads and upgrades

A reload re-reads the `imagenext` blocks and rewrites `effective.toml`. The configuration test checks the settings
first (unknown settings, bad values, a block in the wrong context, a missing `root`):

```sh
sudo nginx -t && sudo systemctl reload nginx
```

Upgrading the package replaces the module and the converter together. The converter is started for each
conversion, so the next one is the new version. `nginx -s reload` (`systemctl reload nginx`) keeps using the module
nginx loaded first, so when nginx is running and passes `nginx -t`, the package performs nginx's online upgrade (a new
master process starts and the old one quits; no connection is dropped. `invoke-rc.d nginx upgrade` on Debian and
Ubuntu, `nginx-upgrade` on RHEL-compatible systems), and restarts nginx if that fails. When `nginx -t` fails it does
nothing and prints a warning. To load the module again by hand, use that upgrade or a restart, not a reload. See
[Upgrades and resets](../operations/upgrades).

The module is built for one nginx version. When the distribution ships an nginx the module is not built for yet:

- `apt upgrade` / `dnf upgrade` **keeps nginx back** until the matching module is published. Wait for it.
- `apt full-upgrade`, `apt install nginx` and release upgrades may offer to **remove** the module instead
  (`The following packages will be REMOVED: libnginx-mod-http-imagenext`). Answer no: nginx would then fail at its
  next restart on the `imagenext { }` blocks left in the configuration (`unknown directive "imagenext"`).

## Removing

**Remove the configuration first, then the package.** nginx has no way to skip an unknown directive: if the package
goes first, the `imagenext { }` blocks left behind make the next restart or reboot fail (`unknown directive
"imagenext"`), taking the whole site down. Removing the package (or an `apt full-upgrade` that would remove it) prints a warning
naming the files that still use the directives; it does not stop the removal.

1. Remove the `imagenext { }` blocks and reload: `sudo nginx -t && sudo systemctl reload nginx`.
2. Remove the package (`sudo apt remove libnginx-mod-http-imagenext` / `sudo dnf remove nginx-module-imagenext`).
3. Delete `cache_dir` and `state_dir` (`/var/lib/imagenext/<site>`), unless another form takes over the site (below).

See [Removing](../guide/install#removing).

## Switching between Apache and nginx

The cache and the records belong to the site (`/var/lib/imagenext/<site>/`, named after the document root), not to the
module. Moving a site from the Apache module to this one (or back) keeps every variant: nothing is converted again.

1. Remove the Apache module's settings (`ImageNext On`) and reload Apache.
2. Install this module, add the `imagenext { }` block to the `server` with the same `root`, reload nginx.
3. Remove the Apache module package if Apache is gone. Keep `/var/lib/imagenext/<site>`.

Both modules can also be installed together, for example with Apache behind nginx on another port. Enable image/next
in only one of the two servers for a site.

## Troubleshooting

| Symptom | Cause |
|---|---|
| Always the original, `store.error` in the error log, no variants written | The nginx user cannot write the cache or state directory; on RHEL with a moved directory, label it for [SELinux](#selinux). |
| Always the original, `disk.low` in the error log | Less free space than `min_free` ([Disk space](#disk-space)). |
| Always the original, `convert.spawn_failed` in the error log | The converter cannot start: check that it is installed and executable, and that SELinux ([labels](#selinux)) / AppArmor allows nginx to run it. |
| Always the original, no errors | The server has no `imagenext { }` block, the location has `imagenext off;`, or the request is not one the module handles ([Which requests it handles](./configuration#which-requests-it-handles)). |
| `MDB_READERS_FULL` in the error log | `records_max_readers` is lower than the number of nginx processes; those decide from the files alone. Raise it. |

More in the common [Troubleshooting](../operations/troubleshooting).
