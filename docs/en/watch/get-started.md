---
title: "Getting started"
description: "Install imagenext-watch, write watch.toml, add the web server rules and start the service to convert images as they change."
---

# Getting started

## 1. Install

For apt, dnf and FreeBSD's pkg, add the pkg.imagenext.net repository once as described in
[Installation](../guide/install), then:

```sh
sudo apt install imagenext-watch    # Debian / Ubuntu
sudo dnf install imagenext-watch    # RHEL-compatible
pkg install imagenext-watch         # FreeBSD
brew install imagenext/tap/imagenext-watch    # macOS
imagenext-watch version
```

```powershell
# Windows, as administrator: installs to %ProgramFiles%\imagenext and adds it to the PATH
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-watch
```

(winget, Chocolatey and Scoop packages are planned; until they are published, use the install script.)

On Linux and FreeBSD the package also installs the service, disabled: a systemd unit `imagenext-watch.service`, or
the rc.d script `/usr/local/etc/rc.d/imagenext_watch` ([FreeBSD services](../reference/configuration#freebsd-services)).
It runs as the web server's user (`www-data`, `apache` on RHEL-compatible systems, `www` on FreeBSD:
[the user that converts](../reference/configuration#service-user)). On Windows the script installs the program only;
you register the service in step 3. On macOS, which is for trying it locally, there is no service: run it in the
foreground (step 4).

## 2. Write watch.toml

`imagenext-watch` always reads a configuration file, `/etc/imagenext/watch.toml` (Windows:
`%ProgramData%\imagenext\watch.toml`; FreeBSD: copy `/usr/local/etc/imagenext/watch.toml.sample` to `watch.toml`), or
the one given with `--config`. A service started at boot should not depend
on a command line that only exists in someone's shell history.

```toml
# /etc/imagenext/watch.toml
root = "/var/www/html"
cache_dir = "/var/www/html/imagenext"   # the default: <root>/imagenext
policy = "webp"

inventory = "0 3 * * *"   # full check every day at 03:00 (server time), and once at start; FreeBSD: "1h"
settle = "2s"             # wait until a file has stopped changing for this long
```

Keep the cache inside the root: every web server can then serve variants with its normal file handling. Records and
locks go to the state directory, by default `/var/lib/imagenext/var-www-html/state`, outside the document root.
`inventory` and `settle` are optional; the values above are the defaults (on FreeBSD, `inventory` defaults to `"1h"`:
[FreeBSD: directories only](./operations#freebsd-directories-only)). All keys:
[Configuration](../reference/configuration).

`inventory` also accepts `@hourly`, `@daily` or an interval such as `"4h"`
([duration](../reference/configuration#durations)). See [Inventories](./operations#inventories).

The service runs as the web server's user, so the variants it writes (`0644`, directories `0755`, whatever the
umask) are readable by the web server as they are. `group` and `file_mode` are needed only if another user converts
([Permissions](../reference/configuration#permissions)).

## 3. The service

**With a Linux or FreeBSD package, there is nothing to do here**: the service is installed; you enable it in step 6.
If your site is served by another user than the default (nginx on a RHEL-compatible system, for example), change it
now: [The user that converts](../reference/configuration#service-user).

**On Windows, or with an archive**, register it with `service install`. It writes the same unit or rc.d script the
packages ship (on Windows, a service running as `LocalService`, restarted if it fails), creates `cache_dir` and the
site's directory under `/var/lib/imagenext` ([elsewhere on other systems](../reference/configuration#per-operating-system))
and hands them to the service user. It first shows what it will do and asks, then checks that every step can be done and changes nothing if
a check fails ([Commands that change the system](../reference/system-changes)). It does not start the service.

```sh
sudo imagenext-watch service install
```

```powershell
imagenext-watch service install --config C:\ProgramData\imagenext\watch.toml
```

Details and the unit itself: [Operations](./operations#the-service).

## 4. Check, and try it in the foreground

```sh
sudo -u www-data imagenext-watch check     # RHEL: -u apache (or nginx); FreeBSD: su -m www -c 'imagenext-watch check'
```

`check` validates `watch.toml`, the permissions, whether the root's file system sends change notifications and, on
Linux, how many directories will be watched against the system limit
([the watch limit](./operations#linux-the-watch-limit)). The cache and state directories do not exist yet: `check`
lists them as created when the service starts. The document root usually belongs to root, so the service creates them
as root at each start (`prepare`) and hands them to its user.

To try it in the foreground before that, create them the same way first:

```sh
sudo imagenext-watch prepare               # to the web server user; another: --user nginx. FreeBSD: as root
sudo -u www-data imagenext-watch
```

Without a command, `imagenext-watch` runs in the foreground, as the service does. It logs to stderr: `start`, the first
inventory, then one `convert.done` line per converted image. Copy an image into the root and watch it being converted.
Stop it with Ctrl+C. On macOS, this is how you run it.

The first inventory converts the whole site and can take hours on a large one. Keep `jobs = 1` on a small server; the
service runs at low priority (`Nice=10`, idle I/O). See [Load](./operations#load).

## 5. Serve

Generate the configuration for your web server and add it once:

- [nginx](../guide/serve-nginx): `imagenext-watch gen nginx`
- [Apache (.htaccess)](../guide/serve-apache): `imagenext-watch gen htaccess`
- [IIS](../guide/serve-iis): `imagenext-watch gen iis`

## 6. Start the service

```sh
sudo systemctl enable --now imagenext-watch
journalctl -u imagenext-watch -f
```

```sh
# FreeBSD
sysrc imagenext_watch_enable=YES
service imagenext_watch start
tail -f /var/log/imagenext-watch.log
```

```powershell
Start-Service imagenext-watch
```

From now on, a new or replaced image is converted a few seconds after it is written, and deploys need nothing extra.

::: warning Deploys that delete the cache
`rsync --delete`, `git clean -fdx` or replacing the whole document root removes `<root>/imagenext`. Exclude it
(`--exclude=/imagenext/`, `git clean -e imagenext`) or move `cache_dir` outside the root. If it happens anyway,
originals are served and `imagenext-watch` converts everything again at once ([Deploys](./operations#deploys)).
:::

Running it day to day: [Operations](./operations).
