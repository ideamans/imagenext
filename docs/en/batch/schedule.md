---
title: "cron and deploys"
description: "When and how to run imagenext-batch: after deploys, with cron, systemd timers or Task Scheduler, and in time-limited slices."
---

# cron and deploys

The web server serves a variant as long as its file exists, so the batch is what keeps variants in step
with the originals. Run it **after every deploy** and **on a schedule** (for uploads through a CMS).

A run with nothing to do only `stat`s files: frequent runs are cheap. On Linux, use the
[systemd timer](#systemd-timer); on FreeBSD and shared hosting, [cron](#cron).

On a machine where you can run a service, [imagenext-watch](../watch/) converts new images within seconds
instead of at the next run, and needs no cron.

## After a deploy

```sh
# at the end of your deploy script, as the web server's user
imagenext-batch run --quiet
```

### Deploys that delete the cache

::: warning
`rsync --delete`, `git clean -fdx` and deploys that replace the whole document root remove `<root>/imagenext`
with everything the batch made. Exclude it from the deploy, or move `cache_dir` outside the root
([nginx](../guide/serve-nginx), [Apache](../guide/serve-apache), [IIS](../guide/serve-iis)):

```sh
rsync -a --delete --exclude=/imagenext/ build/ /var/www/html/
git clean -fdx -e imagenext            # and add /imagenext/ to .gitignore
```

If it is deleted anyway, originals are served until the next `run` converts everything again.
:::

## systemd timer {#systemd-timer}

On Linux, schedule it with a systemd timer: it needs nothing else installed. **This is the way to use on Debian 12
and later and on Amazon Linux 2023**, which install no cron daemon: a line in `/etc/cron.d` is never run there, and
nothing tells you so.

Run it after the first run as root has created the directories ([Getting started](./get-started#convert)):

```sh
sudo imagenext-batch gen systemd --out /etc/systemd/system   # writes imagenext-batch.service and .timer
sudo systemctl daemon-reload
sudo systemctl enable --now imagenext-batch.timer
systemctl list-timers imagenext-batch.timer                   # when it runs next
```

The service runs `imagenext-batch run --quiet` every 15 minutes as the web server's user (`www-data`; `apache` on
RHEL-compatible systems). A site served by nginx alone on a RHEL-compatible system has no `apache` user: add
`--user nginx` to `gen systemd`, as to the first run. `gen systemd` refuses a user who cannot read `root` or write the
cache. The generated service has `Nice=10` and `IOSchedulingClass=idle`; its output goes to the journal
(`journalctl -u imagenext-batch`). Without `--out`, `gen systemd` prints the service and `gen systemd --timer` the
timer, to write them yourself.

## cron

Where there is no systemd (FreeBSD), or you prefer cron. **cron must be installed and running**: Debian 12 and later and
Amazon Linux 2023 have none by default. Install it first, or use the [systemd timer](#systemd-timer):

```sh
sudo apt install cron                                        # Debian
sudo dnf install cronie && sudo systemctl enable --now crond   # Amazon Linux 2023
```

Run it as the web server's user ([Permissions](./operations#permissions)), after the first run as root has created the
directories ([Getting started](./get-started#convert)):

::: code-group

```sh [Debian / Ubuntu]
# /etc/cron.d/imagenext
*/15 * * * * www-data nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet
```

```sh [RHEL-compatible]
# /etc/cron.d/imagenext   (nginx sites: nginx instead of apache)
*/15 * * * * apache nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet
```

```sh [FreeBSD]
# /etc/cron.d/imagenext   (FreeBSD has no ionice: nice only)
*/15 * * * * www nice -n 10 /usr/local/bin/imagenext-batch run --quiet
```

```sh [Control panel (shared hosting)]
# A user crontab: no user column, absolute paths
*/15 * * * * /home/you/imagenext/imagenext-batch run --quiet --max-time 50s --config /home/you/imagenext/batch.toml
```

:::

`nice` and `ionice -c3` (idle I/O) keep a long run from slowing the site. A run converts only originals whose time
changed, so after the first one it is short; a first run of a large site can take hours, so start it off-peak or in
[slices](#time-limited-slices), and keep `jobs = 1` on a small server.

A failing cron job shows nothing on the site: its output goes by mail to the crontab's owner. Make sure that mail
reaches you (`MAILTO=` at the top of the file, or the mail address in the control panel). On shared hosting, the
binary needs permission `755` ([Shared hosting without SSH](./get-started#shared-hosting-without-ssh)).

cron does not need a configuration file: `--root` alone uses the default settings, with the cache in
`<root>/imagenext` and the records in `/var/lib/imagenext/<site>/state` (`--cache` and `--state` choose others). Generate
the web server rules with the same options (`imagenext-batch gen nginx --root /var/www/html`).

```sh
*/15 * * * * www-data nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet --root /var/www/html
```

Instead of `/etc/cron.d`, the web server user's crontab works too (`sudo crontab -u www-data -e`, without the user
column). cron runs with a different umask from your shell; that does not matter, because the batch applies `file_mode`
and `dir_mode` itself.

## Windows

Create the task as administrator, with an account that runs without anyone logged on. Without `-User` (`/RU` in
`schtasks`), Task Scheduler runs it only while the user who created it is logged on, which on a server is never.
`SYSTEM` can write the cache and the state directory; the IIS application pool only reads them.

```powershell
$a = New-ScheduledTaskAction -Execute "$env:ProgramFiles\imagenext\imagenext-batch.exe" `
       -Argument 'run --quiet --config C:\ProgramData\imagenext\batch.toml'
$t = New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Minutes 15)
Register-ScheduledTask -TaskName imagenext -Action $a -Trigger $t -User SYSTEM
Start-ScheduledTask imagenext; Get-ScheduledTaskInfo imagenext   # LastTaskResult 0 = success
```

The same with `schtasks`: `schtasks /Create /TN imagenext /SC MINUTE /MO 15 /RU SYSTEM /TR "…"`.

## Time-limited slices

Hosts that limit how long a job may run: stop early and continue next time.

```sh
imagenext-batch run --max-time 50s    # exit code 4: stopped early, more to do
while imagenext-batch run --max-time 50s; [ $? -eq 4 ]; do :; done
```

A run that is killed loses nothing: finished conversions are recorded.

## One at a time

A second `run` while one is working exits with code `3` immediately; overlapping cron jobs are harmless.
