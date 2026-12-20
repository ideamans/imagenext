---
title: "Getting started"
description: "Install imagenext-batch, configure it, convert a site, then pick the page for your web server. Also on shared hosting with only FTP and cron."
---

# Getting started

On shared hosting with FTP / SFTP and a control panel but no SSH, follow
[Shared hosting without SSH](#shared-hosting-without-ssh) instead. If the host runs PHP, [the PHP form](../php/) is
easier still: it does the same from a page in your browser.

## 1. Install

Install `imagenext-batch` for your system, as on [Installation](./install). On Debian or Ubuntu, for example, add the
repository there once, then:

```sh
sudo apt install imagenext-batch
```

## 2. Configure {#configure}

Write the configuration file (or pass another with `--config <path>`):

::: code-group

```toml [Linux: /etc/imagenext/batch.toml]
root = "/var/www/html"
policy = "webp"
```

```toml [FreeBSD: /usr/local/etc/imagenext/batch.toml]
# copy batch.toml.sample, which already has the apache24 document root
root = "/usr/local/www/apache24/data"
policy = "webp"
```

```toml [Windows: %ProgramData%\imagenext\batch.toml]
root = 'C:\inetpub\wwwroot'
policy = "webp"
```

:::

Variants go to `<root>/imagenext` (`cache_dir`): every web server can then serve them with its normal file handling.
Records and locks go to `state_dir`, by default `/var/lib/imagenext/<site>/state` (for example
`/var/lib/imagenext/var-www-html/state`), outside the document root
([other systems](../reference/configuration#per-operating-system)). All keys: [Configuration](../reference/configuration).

`check` validates the file and reports, for the user who runs it, what it can and cannot write. It changes nothing:

```sh
sudo -u www-data imagenext-batch check          # Debian / Ubuntu
sudo -u apache imagenext-batch check            # RHEL-compatible (nginx: -u nginx)
su -m www -c 'imagenext-batch check'            # FreeBSD
```

Directories that do not exist yet are listed as created by the first run as root (step 3).

## 3. Convert {#convert}

Run it **once as root** (Windows: as administrator). The first run creates `cache_dir` and the site's state directory and
hands them to the web server's user (`www-data`; `apache` on RHEL-compatible systems, `www` on FreeBSD; another with
`--user nginx`), so that later runs from the timer or cron work as that user:

```sh
sudo imagenext-batch run            # FreeBSD: imagenext-batch run, as root
```

```text
converted 1,204 originals in 3m12s
  adopted 1,151   rejected 49   unsupported 0   failed 4
  412.6 MB → 118.3 MB (-71.3 %)
```

From then on, run it as the web server's user ([the user that converts](../reference/configuration#service-user)):
the files it writes (`0644`, directories `0755`, whatever the umask) are readable by the web server as they are.
`group` and `file_mode` are needed only if another user, such as a deploy user, also runs it
([Permissions](./operations#permissions)).

The first run converts the whole site and can take hours on a large one. Keep `jobs = 1` on a small server, run it at
low priority (`nice -n 10 ionice -c3` on Linux, `nice -n 10` on FreeBSD), or convert in slices: repeat
`imagenext-batch run --max-time 10m` until the exit code is no longer `4`. Later runs convert only what changed.

## 4. Serve

Generate the configuration for your web server:

- [nginx](../guide/serve-nginx): `imagenext-batch gen nginx`
- [Apache (.htaccess)](../guide/serve-apache): `imagenext-batch gen htaccess`
- [IIS](../guide/serve-iis): `imagenext-batch gen iis`

## 5. Keep it fresh

Run the batch after every deploy and on a schedule ([cron and deploys](./schedule)). On Linux, a systemd timer runs it
every 15 minutes as the web server's user (RHEL-compatible sites served by nginx: add `--user nginx` to `gen systemd`);
on FreeBSD, use [cron](./schedule#cron):

```sh
sudo imagenext-batch gen systemd --out /etc/systemd/system
sudo systemctl daemon-reload
sudo systemctl enable --now imagenext-batch.timer
```

Debian 12 and later and Amazon Linux 2023 have no cron daemon: there, a line in `/etc/cron.d` never runs. Without cron:
[CGI and web cron](./cgi). If you can run a service, [imagenext-watch](../watch/) converts new images within seconds
instead, with the same web server rules.

::: warning Deploys that delete the cache
`rsync --delete`, `git clean -fdx` or replacing the whole document root removes `<root>/imagenext`. Exclude it
(`--exclude=/imagenext/`, `git clean -e imagenext`) or move `cache_dir` outside the root
([details](./schedule#deploys-that-delete-the-cache)).
:::

## Shared hosting without SSH {#shared-hosting-without-ssh}

With only FTP / SFTP and the control panel's cron, do everything that needs a command line on your own computer, and
let cron run the rest. Write the files on your computer, then upload them.

1. **Download** the archive for the host from
   `https://pkg.imagenext.net/download/imagenext-batch/latest/`: `linux_amd64` for almost every shared host (x86_64
   Linux), `freebsd_amd64` for a FreeBSD host. Extract it on your computer.
2. **Write `batch.toml`.** `root` is the absolute path of the document root, as the control panel shows it. Set
   `state_dir` too, so that you know where to look for the results:

   ```toml
   root = "/home/you/public_html"
   state_dir = "/home/you/imagenext/state"
   policy = "webp"
   ```

3. **Upload** `imagenext-batch` and `batch.toml` to `/home/you/imagenext/`, outside the document root, in binary mode.
   Then set the permission of `imagenext-batch` to **755** in the FTP client ("change permissions" / "attributes").
   Most FTP clients drop the executable bit, and cron then fails on every run without anything visible on the site.
4. **Generate the rules on your computer.** Download the archive for your computer too (Windows, macOS or Linux) and run
   `imagenext-batch gen htaccess --config batch.toml > htaccess.txt`. The rules contain no paths, so they are the same
   as on the host. Paste them at the top of `public_html/.htaccess` ([Apache (.htaccess)](../guide/serve-apache)).
5. **Add the cron line** in the control panel. It has no user column and needs absolute paths:

   ```sh
   */15 * * * * /home/you/imagenext/imagenext-batch run --quiet --max-time 50s --config /home/you/imagenext/batch.toml
   ```

   Run as your own user: on shared hosting, the web server reads your files as you or through their read permission,
   so there is no web server's user to switch to.

To see the first run without waiting, set the line to `* * * * *` until it has run once, then back to `*/15`. Then
check over FTP:

- `public_html/imagenext/` exists and holds `.webp` files next to the paths of your images;
- `/home/you/imagenext/state/last-run.json` has the time and counts of the last run;
- an image of the site returns `Content-Type: image/webp` in the browser's developer tools (Network tab).

If nothing appears, let cron write what `check` says: add a line
`* * * * * /home/you/imagenext/imagenext-batch check --config /home/you/imagenext/batch.toml > /home/you/imagenext/check.txt 2>&1`,
fetch `check.txt` a minute later and remove the line. Set the cron mail address in the control panel to your own, so
that a failing run reaches you.
