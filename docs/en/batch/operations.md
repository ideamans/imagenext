---
title: "Operations"
description: "Permissions, load, disk space, logs and monitoring, settings changes, removal and troubleshooting for imagenext-batch."
---

# Operations

## Permissions

Run the batch as the web server's user (`www-data`; `apache` on RHEL-compatible systems, `www` on FreeBSD:
[the user that converts](../reference/configuration#service-user)). It writes `cache_dir` and the state directory and
owns what it writes; the web server reads the variants as its own files. Variants are written as `file_mode`
(default `0644`) and directories as `dir_mode` (default `0755`), whatever the umask of cron or your shell.

Run as root (the first run, or a deploy script running as root), it creates `cache_dir` and the state directory and
hands them, with everything it writes, to the web server's user (or to `--user <name>`), so that later runs as that
user can go on. `check` never creates or changes anything. As root it reads only a settings file that root owns and
that no group or other user can write (exit 2 otherwise): a file the web server's user can change, such as a
module's `effective.toml`, is run with `sudo -u www-data imagenext-batch …`.

Only if another user runs the batch (a deploy user, for example), set a shared `group` (setgid is then added to the
cache directories) and, if you like, stricter modes:

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-batch check --web-user www-data
```

`check --web-user` fails if the user is not in `group` or the web server could not read the variants. The state
directory is always owner and group only (`0660` / `2770`). After changing these settings, the next `run` fixes the
mode and group of existing files. See [Permissions](../reference/configuration#permissions) and
[Cache layout](../reference/cache-layout#permissions).

## Load

The first run converts the whole site and can take hours on a large one. Keep `jobs = 1` on a small server, run the
batch with `nice -n 10 ionice -c3` (the [generated systemd unit](./schedule#systemd-timer) does the same), schedule it
off-peak, and use `--max-time` to convert in slices. Later runs convert only what changed. See
[cron and deploys](./schedule) and [Avoiding high load](../operations/#avoiding-high-load).

## Disk space

The batch checks the free space on the file system of `cache_dir` at start and before each image. Below `min_free`
(default `"1GB"`, a [size](../reference/configuration#sizes)) it stops converting and logs `disk.low`; originals are
served meanwhile. `status` shows the free space.

## Logs and monitoring

The batch writes logs to stderr and results to stdout (`--json` for machines). Under cron, redirect
stderr or set `log` → `file`. Events and formats: [Logging](../reference/logging).

```sh
imagenext-batch status            # counts, savings, whether a reset is needed
imagenext-batch explain /img/a.jpg --accept 'image/avif,image/webp'
```

There is no monitoring feature to set up. Watch the log for `convert.failed`, `disk.low` and `state.mismatch`. To
script a check, `imagenext-batch status --json` gives the time of the last run, failures, the number of unconverted
images, free space and whether conversions are suspended. See [Logs and monitoring](../operations/#logs-and-monitoring).

The cache and the state directory can always be rebuilt: leave them out of backups.

## After changing settings

Changing the [conversion settings](../reference/configuration#settings-that-require-a-reset) needs `imagenext-batch reset`, a new `run`, and regenerated web server
rules. See [Upgrades and resets](../operations/upgrades).

## Removing

Remove in this order: the web server rules (then reload the web server), the cron job or timer, then `cache_dir` and
the state directory (`imagenext-batch reset` removes what it made). See [Removing](../guide/install#removing).

## Troubleshooting

| Symptom | Cause |
|---|---|
| exit code `2` | invalid configuration; `imagenext-batch check` says which key |
| exit code `3` | another `run` holds the lock (a cron job overlapping a manual run), or `imagenext-watch` runs for the same site (then the batch is not needed) |
| `unsupported file system` | the cache is on NFS / SMB; use a local directory |
| many `rejected` | expected for well-compressed or tiny images; see [Conversion policies](../guide/policies) |
| an old image after a deploy | the batch has not run since the deploy |
| originals served after a deploy | the deploy deleted `<root>/imagenext` ([Deploys that delete the cache](./schedule#deploys-that-delete-the-cache)) |
| the web server gets `403` for variants | `group` / `file_mode` do not let it read them: `imagenext-batch check --web-user www-data` |
| `disk.low` in the log | less free space than `min_free` ([Disk space](#disk-space)) |

Web-server-specific problems are on the [nginx](../guide/serve-nginx), [Apache](../guide/serve-apache) and [IIS](../guide/serve-iis) pages;
more in the common [Troubleshooting](../operations/troubleshooting).
