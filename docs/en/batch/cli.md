---
title: "Commands"
description: "Commands, options, output and exit codes of imagenext-batch."
---

# Commands

The converter. Every form that does not have a built-in worker uses it, and every form can use it for
maintenance.

```text
imagenext-batch <command> [--config <path> | --root <dir> [--cache <dir>] [--state <dir>]] [--json] [--quiet]
```

Settings come from a [configuration file](../reference/configuration#where-the-batch-and-the-server-read-their-file)
(by default `/etc/imagenext/batch.toml`), or from `--root` alone for a quick start or a cron line.
To convert as originals change, as a service, use [imagenext-watch](../watch/) instead.

## Commands

| Command | |
|---|---|
| `run` | Convert every original that needs it, then remove variants of originals that are gone. |
| `convert <path>...` | Convert specific originals (paths relative to `root`, or absolute inside it). With `--stdin`, the paths are read from standard input instead. |
| `explain <url-path>` | Show the decision for a request, e.g. `explain /img/a.jpg --accept image/webp`. |
| `status` | Counts, savings, whether a reset is needed, free space and whether conversions are suspended (`min_free`). |
| `check` | Validate the configuration, file systems and permissions, and the integrity of the records. |
| `reset` | Remove all variants, marks and records. Shows what it removes, asks, and checks before removing anything ([Commands that change the system](../reference/system-changes)). |
| `gen <target>` | Print a configuration snippet: `nginx`, `htaccess`, `iis`, `systemd` (a service and a timer for `run`), `admin-token` (a new token for [PHP](../php/), and the `'admin_token_sha256' => '…',` line for `config.php`). |
| `version` | The package version, the core and [cache layout](../operations/upgrades#sharing-a-cache) it uses, and the bundled encoders. |
| `llm` | A reference written for AI agents (commands, files, pitfalls). |

## Options

| Option | Commands | |
|---|---|---|
| `--config <path>` | all | See [where the batch reads its file](../reference/configuration#where-the-batch-and-the-server-read-their-file); default `/etc/imagenext/batch.toml`. |
| `--root <dir>` | all | Use this document root and default settings instead of a file. |
| `--cache <dir>` | with `--root` | `cache_dir`, the variants; default `<root>/imagenext`. |
| `--state <dir>` | with `--root` | `state_dir`, the records and locks; default `/var/lib/imagenext/<site>/state` ([defaults](../reference/configuration#defaults-per-form)). |
| `--user <user>` | `gen systemd`, `run` / `convert` as root | The unit's `User` / `Group`, and the user that `run` as root hands `cache_dir`, the site's state directory and what it wrote to; default [the web server's user](../reference/configuration#service-user) (`www-data`, `apache` on RHEL-compatible systems, `www` on FreeBSD). |
| `--split`, `--out <dir>`, `--base <prefix>` | `gen` | As described on the [nginx](../guide/serve-nginx) and [Apache](../guide/serve-apache) pages; `gen systemd --out <dir>` writes the service and the timer. |
| `--timer` | `gen systemd` | Print the timer (every 15 minutes) instead of the service. |
| `--max-time <duration>` | `run` | Stop starting conversions after this long ([duration](../reference/configuration#durations): `50s`, `10m`; a bare number is seconds). |
| `--jobs <n>` | `run`, `convert` | Overrides `jobs`. |
| `--force` | `convert` | Convert even if the record is fresh. |
| `--stdin` | `convert` | Read the paths from standard input, one per line (LF or CRLF; empty lines are skipped; at most 1 MiB, UTF-8), instead of the command line. imagenext-php uses it so that a path taken from a request never becomes part of a command. |
| `--accept <header>` | `explain` | The `Accept` header to decide for. |
| `--web-user <user>` | `check` | Also check that this user can read the variants with `group` and `file_mode` ([Permissions](../reference/configuration#permissions)). |
| `--yes` | `reset` | Do not ask; the changes are still shown and checked. |
| `--dry-run` | `reset` | Show the changes and run the checks; change nothing. |
| `--json` | all | Machine-readable output. |
| `--quiet` | all | Only errors on the terminal. A `log` → `file` keeps its `level`. |

## Output

```text
$ imagenext-batch run
converted 1,204 originals in 3m12s
  adopted 1,151   rejected 49   unsupported 0   failed 4
  412.6 MB → 118.3 MB (-71.3 %)
  pruned 3 records of removed originals
```

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success (individual images that could not be converted are not errors; see `status`). |
| `1` | A runtime error (file system, database). |
| `2` | Invalid usage or configuration (also a state directory that belongs to another cache directory, `state.mismatch`, and `gen systemd` for a user that cannot read the root or write the cache). |
| `3` | Another `run`, or an `imagenext-watch` on the same site, holds the lock (while `imagenext-watch` runs, a `run` from cron exits with this at once). |
| `4` | Stopped at `--max-time`; run again to continue. |
| `5` | `reset`: nothing was changed (not confirmed, or a check failed). |

```sh
# Finish a long backlog in short slices.
while imagenext-batch run --max-time 50s; [ $? -eq 4 ]; do :; done
```
