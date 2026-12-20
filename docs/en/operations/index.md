---
title: Running in production
description: Scheduling conversions, permissions, load, disk space, monitoring, several servers and backups for image/next in production.
---

# Running in production

## Scheduling conversions

| Form | What converts | Schedule |
|---|---|---|
| [Watch](../watch/operations) with [nginx](../guide/serve-nginx), [Apache](../guide/serve-apache), [IIS](../guide/serve-iis) | `imagenext-watch`, seconds after an original changes | its own inventories (`inventory`, daily by default, hourly on FreeBSD); no cron |
| [Batch](../batch/schedule) with the same rules | `imagenext-batch run` | after each deploy, and every 5-30 minutes |
| [PHP](../php/operations) | bundled `imagenext-batch`, started after responses (or cron `run`) | every 5-15 minutes if cron is used |
| [Web server](../server/operations) | built in, after responses | none (optionally a nightly `run` to prune) |
| [Apache module](../apache-module/operations), [nginx module](../nginx-module/operations) | bundled converter, started after responses | none |

A run with nothing to do only `stat`s files; it is cheap even on large sites.

## Permissions

image/next runs as the web server's user (`www-data` on Debian / Ubuntu, `apache` on RHEL-compatible systems, `www`
on FreeBSD): the units of `imagenext-watch` and `imagenext-server`, the batch from cron and the modules alike. What it
writes gets the modes `file_mode` / `dir_mode` (`0644` / `0755` by default, like most published files) whatever the
umask of cron, systemd or your shell, and the web server reads it as its own files. There is no dedicated `imagenext`
user, and nothing to set up. Another user for nginx on RHEL-compatible systems:
[The user that converts](../reference/configuration#service-user).

Only when another user converts (a deploy user running `imagenext-batch`, for example), let the web server read the
variants through a shared group:

```toml
group = "www-data"     # a group the converting user belongs to
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-batch check --web-user www-data
```

The next run or inventory fixes the mode and group of existing files. Keys:
[Configuration](../reference/configuration#permissions); who needs what in each form:
[Cache layout](../reference/cache-layout#permissions). On RHEL-family systems with SELinux, a `cache_dir` or `state_dir`
outside `/var/lib/imagenext` must be labeled: see [Installation](../guide/install#selinux).

## Avoiding high load

The first conversion of a large site can take hours. It runs alongside the site, so keep it gentle:

- `jobs = 1` converts one image at a time; keep it on small servers. AVIF encoding of a large photo can take several
  seconds of one CPU; WebP is several times faster.
- The `imagenext-watch` unit (installed by the package, or by `service install`) runs with `Nice=10` and
  `IOSchedulingClass=idle`. Run `imagenext-batch` from cron the same way: `nice -n 10 ionice -c3 imagenext-batch run`,
  in slices with `--max-time` if needed.
- Inventories compare file times and convert only what changed, so once the cache is complete, the inventory at start
  (after a reboot, for example) is light. Schedule the regular `inventory` off-peak.
- Disk: variants are usually 25-50 % of the originals' size.

## Disk space

Conversions stop while free space on the file system of `cache_dir` is below `min_free` (default `"1GB"`): originals
are served, and the log says `disk.low` and later `disk.ok`. `status` shows the free space and whether conversions are
suspended. See [Configuration](../reference/configuration#work).

## Logs and monitoring

See [Logging](../reference/logging) for events, formats and destinations. image/next has no monitoring feature of its
own; keep it simple:

- Under systemd, `Restart=on-failure` restarts `imagenext-watch` and `imagenext-server` if they stop; on FreeBSD the
  rc.d scripts start them through `daemon(8) -r`, which does the same.
- Watch the logs for `convert.failed`, `disk.low`, `watch.limit`, `watch.overflow` and `state.mismatch`. Failures are
  logged with the original's path.
- To script a check, `status --json` gives the last inventory time, failures, the number of unconverted images, free
  space and whether conversions are suspended.
- Modules log record database errors to the web server's error log. Serving goes on from the files, less
  precisely; fix the cause (permissions, `records_max_readers`) or reset.

## Several servers

Several web servers behind a load balancer are not a feature of image/next: each server converts into its own cache, or
you distribute the variants yourself. The cache must be on a local file system on each server.

## Backups

`cache_dir` and `state_dir` can always be rebuilt from the originals: exclude them from backups. After a restore,
the next run or inventory (or the requests, in the other forms) converts again.

## Removing image/next

Remove the web server rules first, then the service, then the directories:
[Installation](../guide/install#removing).
