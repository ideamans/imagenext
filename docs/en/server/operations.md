---
title: "Operations"
description: "Running imagenext-server: command line, the service (systemd, rc.d, Windows), SELinux, signals, health checks, disk space, logs, removal and troubleshooting."
---

# Operations

## Command line

```text
imagenext-server [--config <path>] [--listen <addr>]
imagenext-server check | version | llm
imagenext-server prepare [--user <user>] [--dry-run]
imagenext-server service install | uninstall [--config <path>] [--user <user>] [--yes | --dry-run] [--json]
```

`--listen` overrides `listen`. Without `--config`, the daemon reads `IMAGENEXT_CONFIG` or `/etc/imagenext/server.toml`
([Where the batch and the server read their file](../reference/configuration#where-the-batch-and-the-server-read-their-file)).
`check` exits with `0` when the daemon can run (warnings allowed), `2` when the settings are invalid and `1` when
something else would stop it. `prepare` (as root) creates the site's directory and hands it to `--user`, by default
the service's own user (the unit's `User=`), else the web server's; the unit and the rc.d script run it for you.

## systemd

The Linux package installs `imagenext-server.service`, disabled. It runs as the web server's user (`www-data`;
`apache` on RHEL-compatible systems):

```ini
[Service]
User=www-data
Group=www-data
ExecStartPre=+/usr/bin/imagenext-server prepare --config /etc/imagenext/server.toml
ExecStart=/usr/bin/imagenext-server --config /etc/imagenext/server.toml
Restart=on-failure
```

`ExecStartPre=+…` runs as root before the daemon: it creates the site's directory under `/var/lib/imagenext` if it is
missing and hands it to that user. The daemon itself never runs as root. To run it as another user (nginx on a
RHEL-compatible system, for example): [The user that converts](../reference/configuration#service-user).

```sh
sudo systemctl enable --now imagenext-server
journalctl -u imagenext-server -f
```

## FreeBSD

The package installs the rc.d script `/usr/local/etc/rc.d/imagenext_server`, disabled, run as `www` through
`daemon(8)`, and `server.toml.sample`:

```sh
cp /usr/local/etc/imagenext/server.toml.sample /usr/local/etc/imagenext/server.toml   # then edit it
sysrc imagenext_server_enable=YES
service imagenext_server start
tail -f /var/log/imagenext-server.log
```

The `imagenext_server_*` variables of `rc.conf` and the log rotation:
[FreeBSD services](../reference/configuration#freebsd-services).

## Running as a service

`service install` is for archive installs and Windows (whose package managers install the program only); the Linux
and FreeBSD packages already include the service. On macOS, which is for testing, run `imagenext-server` in the
foreground.

```sh
sudo imagenext-server service install --config /etc/imagenext/server.toml
```

```powershell
imagenext-server service install --config C:\ProgramData\imagenext\server.toml
Start-Service imagenext-server
```

On Linux it writes the unit above to `/etc/systemd/system/imagenext-server.service` (pointing at the binary's own
path); on FreeBSD the rc.d script above, enabled with `sysrc`; on Windows it registers the `imagenext-server`
service, which runs as `LocalService`. Give that account read access to `root`. The site's directory (by default
`/var/lib/imagenext/<site>/` on Linux; [other systems](../reference/configuration#per-operating-system)) is created
with administrator rights before the daemon starts and handed to that account; if you set `cache_dir` or `state_dir`
elsewhere, give it write access there. On Windows, `service install` replaces the site directory's inherited permissions
with SYSTEM, Administrators and `LocalService` only. None of them starts the service. `service uninstall` removes the unit, script
or service and leaves `server.toml`, the cache and the state.

Both first show what they will change and ask, then check that every step can be done (administrator rights, the
service account's access, no foreign unit or service of that name) and change nothing if a check fails: see
[Commands that change the system](../reference/system-changes).

## SELinux

On RHEL-compatible systems the package installs an SELinux policy module that labels `/var/lib/imagenext`. If you move
`cache_dir` or `state_dir` elsewhere, label that directory too:

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`imagenext-server check` reports SELinux denials as the likely cause when it cannot write there. See
[Installation](../guide/install#selinux).

## Signals

| Signal | |
|---|---|
| `SIGTERM`, `SIGINT` | finish in-flight responses and the current conversion, then exit |
| `SIGHUP` | reopen log files |

Configuration changes need a restart.

## Connections

The server serves at most 4096 connections at once; further clients wait until one closes. A client must send its
request headers within 30 seconds, and a client that takes less than 64 KB of a response in 60 seconds of waiting is
disconnected, so slow clients cannot hold connections and file descriptors forever.

While more than half of the 4096 connections are taken, one client address (IPv4, or an IPv6 /64) may hold at most
128; further connections from it are closed at once. Loopback and private addresses, such as a web server in front on the same
machine or network, are not limited. A CDN's addresses are: this matters only above 2048 simultaneous connections. The units allow 65536 open files
(`LimitNOFILE`). In front of it, the web server applies its own limits as usual.

## Health

`GET /_imagenext/health` answers `200 ok` when the cache and the records are usable, otherwise `503` with the
reason. Point your monitoring or the reverse proxy's health check at it.

## Disk space

Once every 100 image requests the daemon checks the free space on the file system of `cache_dir`. Below `min_free`
(default `"1GB"`, a [size](../reference/configuration#sizes)) it starts no conversions, serves originals (and
variants it already has), and logs `disk.low` once; `disk.ok` when space is back. In proxy mode the copies of the
originals are on the same disk ([Disk usage](./proxy#disk-usage)).

## Logs

Conversions and errors go to stderr (journald; FreeBSD: `/var/log/imagenext-server.log`). Per-request lines only with `log` → `level` = `"debug"`. With
`debug_header = true`, responses carry `X-Imagenext` with the decision. Events:
[Logging](../reference/logging). Watch for `convert.failed`, `disk.low` and `state.mismatch`; systemd restarts the daemon
if it fails (`Restart=on-failure`), as `daemon(8)` does on FreeBSD (logs in `/var/log/imagenext-server.log`, rotated by
`/usr/local/etc/newsyslog.conf.d/imagenext-server.conf`) and the service's recovery actions on Windows. The cache and the state directory can be rebuilt: leave them out of backups
([Backups](../operations/#backups)).

## Removing

Remove in this order: route the web server or reverse proxy away from `imagenext-server` (then reload it), stop and
remove the service (`systemctl disable --now imagenext-server`, or on FreeBSD `service imagenext_server stop` and
`sysrc -x imagenext_server_enable`; then remove the package, or run `imagenext-server service uninstall` for an
archive or on Windows), then delete `cache_dir` and `state_dir`. See
[Removing](../guide/install#removing).

## Troubleshooting

| Symptom | Cause |
|---|---|
| `502 Bad Gateway` | The daemon is not running, or the socket permissions deny the web server. |
| Never a variant, `fs.error` / permission denied in the log | The daemon cannot write `cache_dir` or `state_dir`; on RHEL with a moved directory, label it for [SELinux](#selinux). |
| Originals only, `disk.low` in the log | Less free space than `min_free` ([Disk space](#disk-space)). |
| Always the original | The reverse proxy drops `Accept`, or routes only some paths. |
| Old image after replacing it | Not possible here: freshness is checked on every request. Check the browser or CDN cache. |
| Browsers receive AVIF they cannot show (proxy mode) | The CDN does not vary on `Accept`. |
| `502` in proxy mode | The origin is unreachable, or `origin_host` is wrong. |
| Old image after the origin changed it (proxy mode) | Within `revalidate`; lower it if needed. |

More in the common [Troubleshooting](../operations/troubleshooting).
