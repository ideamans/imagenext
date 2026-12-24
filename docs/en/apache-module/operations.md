---
title: "Operations"
description: "Running mod_imagenext: the bundled converter, disk space, permissions, SELinux, logs, reloads, upgrades, removal and troubleshooting."
---

# Operations

## Conversion

- After sending an original, the module starts the bundled converter
  (`/usr/libexec/imagenext/apache/imagenext-convert`) for that image. It converts at low priority (`nice 10`) and
  exits. At most `jobs` (`ImageNextJobs`) run at the same time and an image is normally not converted twice at once ([locks](../reference/cache-layout#locks)); when every
  slot is busy nothing is started, and a later request for the image tries again. A slot whose converter died is
  taken over once it has not been refreshed for 5 minutes, or at once when its process is gone.
- **After a deploy** that rewrote the images without changing them (a checkout, `rsync -a`), the first request for
  one of them starts the converter even when every slot is busy: it re-stamps that image and every other image the
  deploy rewrote in one pass, without converting and without a slot (`restamp.sweep` in the log;
  [deploys](../reference/records#deploys)). The site is served as before within seconds.
- The converter reads the site's settings from `<state_dir>/effective.toml`, which the module writes at start-up, on every reload and, when the
  settings changed, before starting the converter.
- The converter is a separate process, started with `fork` + `exec` and detached: reloading Apache does not
  interrupt it, and a failing conversion never affects Apache. Stopping or restarting Apache under systemd ends it
  with Apache's other processes (`KillMode=mixed` in the unit); that leaves nothing behind (see the next point).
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
served: the module checks the original first, and Apache answers 404 as usual. To reclaim the space, run
`imagenext-batch run` now and then ([With imagenext-batch](#with-imagenext-batch)).

## With imagenext-batch

The module works on its own. Installing [imagenext-batch](../batch/) next to it adds:

| Command | |
|---|---|
| `run` | convert every image ahead of traffic, and remove variants of deleted originals |
| `status`, `explain` | counts and savings; why an image is served as it is |
| `check --web-user apache` | verify the configuration and permissions |
| `reset` | delete everything image/next wrote |

Point it at the `effective.toml` the module wrote for the site, so it uses the same settings and directories, and run
it as the Apache user, which owns them:

```sh
sudo -u apache imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

Do not write a separate `batch.toml` for the module's cache: its defaults differ from the module's.

## Permissions

The Apache user owns the cache and state directories (the master process creates them with root privileges at
start-up and hands them to it): the module reads them, the converter writes the variants and the records. Since Apache reads what its
own user wrote, the default modes need no change. See [Cache layout](../reference/cache-layout#permissions).

## SELinux

On RHEL-compatible systems the package installs an SELinux policy module: it labels `/var/lib/imagenext`, lets Apache
write there and start the bundled converter. If you move `cache_dir` or `state_dir` elsewhere, label that directory:

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`imagenext-batch check` reports SELinux denials as the likely cause. See
[Installation](../guide/install#selinux).

## Logs

The module and the converter write to the Apache error log. A broken store makes every request fall back to the
original, logged once per minute as `store.error`. Look for `convert.failed`, `disk.low`, `store.error` and
`state.mismatch`. Events: [Logging](../reference/logging). The cache and state directories can be rebuilt: leave them
out of backups ([Backups](../operations/#backups)).

## Reloads and upgrades

A reload re-reads the directives and rewrites `effective.toml`. The configuration test checks the settings first
(unknown directives, bad values, path directives outside the server or a virtual host):

```sh
sudo apachectl configtest && sudo systemctl reload apache2   # Debian, Ubuntu (RHEL-compatible: httpd)
```

`configtest` does not read `.htaccess`; a mistake there shows as a `500` and in the error log.

Upgrading the package replaces the module and the converter together. The converter is started for each
conversion, so the next one is the new version. For the module, the package reloads Apache gracefully when Apache is
running and its configuration passes the test (a running request is not cut); when the test fails it does not reload
and prints a warning. On FreeBSD, run `service apache24 graceful` after `pkg upgrade`. See
[Upgrades and resets](../operations/upgrades).

## Removing

**Remove the configuration first, then the package.** If the package goes first, the `ImageNext` directives left in the
configuration make Apache refuse to start at its next restart (`Invalid command 'ImageNext'`). Removing the package
prints a warning naming the files that still use the directives; it does not stop the removal.

1. Remove the `ImageNext` directives (or set `ImageNext Off`) and reload: `sudo apachectl configtest && sudo systemctl
   reload apache2` (`httpd` on RHEL-compatible systems; FreeBSD: `service apache24 graceful`).
2. Remove the package.
3. Delete `cache_dir` and `state_dir` (`/var/lib/imagenext/<site>`), unless another form takes over the site (below).

To keep a configuration that survives the package's removal, wrap the directives (the warning still names the file):

```apache
<IfModule imagenext_module>
    ImageNext On
</IfModule>
```

See [Removing](../guide/install#removing).

## Switching between Apache and nginx

The cache and the records belong to the site (`/var/lib/imagenext/<site>/`, named after the document root), not to the
module. Moving a site from this module to the nginx module (or back) keeps every variant: nothing is converted again.

1. Remove the `ImageNext` directives and reload Apache.
2. Install the nginx module, add the `imagenext { }` block to the `server` with the same `root`, reload nginx.
3. Remove this package if Apache is gone. Keep `/var/lib/imagenext/<site>`.

Both modules can also be installed together, for example with Apache behind nginx on another port. Enable image/next
in only one of the two servers for a site.

## Troubleshooting

| Symptom | Cause |
|---|---|
| Always the original, `store.error` in the error log, no variants written | The Apache user cannot write the cache or state directory; on RHEL with a moved directory, label it for [SELinux](#selinux). |
| Always the original, `disk.low` in the error log | Less free space than `min_free` ([Disk space](#disk-space)). |
| Always the original, `convert.spawn_failed` in the error log | The converter cannot start: check that it is installed and executable, and that SELinux ([labels](#selinux)) / AppArmor allows Apache to run it. |
| Always the original, no errors | `ImageNext` is Off there (the default), or the request is not one the module handles ([Which requests it handles](./configuration#which-requests-it-handles)). |
| `MDB_READERS_FULL` in the error log | `records_max_readers` (`ImageNextRecordsMaxReaders`) is lower than the number of Apache processes; those decide from the files alone. Raise it. |

More in the common [Troubleshooting](../operations/troubleshooting).
