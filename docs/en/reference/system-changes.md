---
title: "Commands that change the system"
description: "How service install, service uninstall and reset show their changes, ask for confirmation and check that every step can be done before they change anything."
---

# Commands that change the system

Some commands do not convert images but change the machine around them: they register a service, remove one,
or empty the cache. They all work the same way, so that a half-done change never happens.

| Command | What it changes |
|---|---|
| `imagenext-watch service install` / `uninstall` | the `imagenext-watch` service, and the site's directory (`/var/lib/imagenext/<site>` on Linux) ([Operations](../watch/operations#the-service)) |
| `imagenext-server service install` / `uninstall` | the `imagenext-server` service, and the site's directory ([Operations](../server/operations#running-as-a-service)) |
| `imagenext-batch reset` | removes variants, marks and records ([Resetting](../operations/upgrades#resetting)) |

`service install` is for archive installs and Windows. The Linux and FreeBSD packages of `imagenext-watch` and
`imagenext-server` already install the service (a systemd unit or an rc.d script, disabled): with a package, enable it
instead (`systemctl enable --now`, `sysrc …_enable=YES`). Without one, `service install` writes the same unit or rc.d
script (enabling the rc.d script with `sysrc`); on Windows it registers a Windows service. macOS has no service: run
the programs in the foreground. Paths and names per system:
[Per operating system](./configuration#per-operating-system). The examples below are from an archive install on Linux.

Commands that only print (`gen`, `check`, `status`, `explain`) and the conversion itself (`imagenext-batch run`,
`convert`, `imagenext-watch` without a command) do not ask.

## The three steps

1. **Show the plan.** The command lists every change it is about to make (files written or removed, with their
   paths; users created; services registered, stopped or removed) and what it will not do (for example, start the
   service). Nothing has changed yet.
2. **Ask.** `Proceed? [y/N]`. Anything but `y` or `yes` stops without changes.
3. **Check, then act.** Before the first change, it checks that every step can actually be done. If any check
   fails, it lists all failures with a hint for each and **changes nothing**. Only when every check passes does it
   make the changes, in the order of the plan.

```text
$ sudo imagenext-watch service install --config /etc/imagenext/watch.toml
This will:
  1. create /var/lib/imagenext/var-www-html owned by www-data
  2. write /etc/systemd/system/imagenext-watch.service (new)
       User=www-data
       ExecStart=/usr/local/bin/imagenext-watch --config /etc/imagenext/watch.toml
  3. run systemctl daemon-reload
It will not enable or start the service.
Proceed? [y/N] y
Checking:
  ok    running as root
  ok    systemd is running
  ok    /etc/imagenext/watch.toml is valid
  ok    www-data can read /usr/local/bin/imagenext-watch and /etc/imagenext/watch.toml
  ok    www-data can read /var/www/html
  ok    www-data can write /var/www/html/imagenext
  ok    /var/lib/imagenext/var-www-html can be created (or is already owned by www-data)
  ok    no other unit is named imagenext-watch.service
Done. Start it with: sudo systemctl enable --now imagenext-watch
```

```text
Checking:
  ok    running as root
  ok    systemd is running
  ok    /etc/imagenext/watch.toml is valid
  FAIL  www-data cannot write /var/www/html/imagenext
        sudo chown -R www-data: /var/www/html/imagenext
Nothing was changed.
```

If a step still fails after the checks passed (a disk filling up at that moment, for example), the command undoes
the steps it already made, reports the error and exits with code `1`.

## What is checked

| Command | Checks |
|---|---|
| `service install` (Linux, FreeBSD) | running as root; the service manager is there (Linux: systemd is the init system; FreeBSD: rc.d); the configuration file (`watch.toml` / `server.toml`) is valid; the service user ([the web server's](./configuration#service-user), or `--user`) exists; that user can read the binary, the configuration file and the root, and write the cache and state directories (the site's directory can be created for it, or already belongs to it); no unit or rc.d script of that name exists that image/next did not write |
| `service install` (Windows) | running as Administrator; the service manager can be reached; the configuration file is valid; `LocalService` can read the binary, the configuration file and the root, and write the cache and state directories; no service of that name exists that image/next did not register |
| `service uninstall` | running as root / Administrator; the unit, rc.d script or service exists and was written by `service install` (one a package installed is removed with the package) |
| `reset` | the state directory is image/next's (it holds `settings`), and the cache and state directories are writable; no `run` and no `imagenext-watch` holds the lock |

A unit or service that image/next already wrote with the same content makes `service install` report "nothing to
do" and exit with `0`. One with other content is listed in the plan as **replace**, with the lines that change.
Where a package already installed the service, `service install` says so, changes nothing and exits with `0`.
`service uninstall` of a running service lists stopping it as the first step.

`reset` still exits with code `3` when a `run` or an `imagenext-watch` holds the lock, before any change.

## Without a terminal

| Option | |
|---|---|
| `--yes` | Skip the question; the plan is still printed and the checks still run. For scripts and provisioning. |
| `--dry-run` | Print the plan and run the checks, change nothing. Exit code `0` if every check passes, otherwise `5`. |

Without `--yes`, a command whose input is not a terminal prints the plan and stops: it never waits for an answer
that cannot come. With `--json`, the plan and the checks are printed as JSON.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Done, or nothing to do. |
| `1` | A step failed after the checks passed; the steps already made were undone. |
| `5` | **Nothing was changed**: the answer was not `y`, there was no terminal and no `--yes`, or a check failed. |
