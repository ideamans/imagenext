---
title: "Operations"
description: "Background conversion, cron alternatives, disk space, deploys, logs, updates, removal and troubleshooting for imagenext-php."
---

# Operations

## Conversion

- With `'background' => 'auto'`, conversion follows traffic: the first request for an image gets the original,
  and the image is converted right after that response.
- Hosts that forbid starting programs from PHP: use cron
  (`*/10 * * * * .../imagenext/bin/linux-amd64/imagenext-batch run --max-time 50s --config .../imagenext/.state/effective.toml`,
  with your host's platform; the setup page shows the line) or a web cron calling [your own CGI script](../batch/cgi).
- **Originals replaced under the same name**: with `'serve' => 'php'` (the default), the next request for the image
  finds the variant older than the original, gets the new original (with the short cache) and starts its conversion;
  the request after the conversion gets the new variant. With `'serve' => 'direct'` the old variant is sent as long
  as it exists: *Convert now* on the setup page, or a cron line as above, converts the changed originals again.
  PHP notices the change because the modification time differs from the variant's; a replacement that keeps exactly
  the same time is noticed only by `imagenext-batch run`, through its records (by the size).
- A cron line is still useful with `php`: it converts images nobody has requested yet and removes the variants of
  deleted originals.
- **After changing conversion settings** in `config.php` (`policy`, quality, …), `imagenext.php` serves originals
  and rebuilds the cache in the background by itself; `?status` shows the progress
  ([Changing settings](./configuration#changing-settings)). With `'background' => 'off'`, click *Convert now*.
- An image that could not be converted right away (every slot busy) is converted on a later request.
- **After a deploy** that rewrote the images without changing them (a checkout, `rsync -a`), the first request for
  one of them starts the converter even when every slot is busy: it re-stamps that image and every other image the
  deploy rewrote in one pass, without converting (`restamp.sweep` in the log; [deploys](../reference/records#deploys)).
- Before it starts the converter, `imagenext.php` checks the free space on the file system of `cache/`. Below
  `min_free` (default `'1GB'`, a [size](../reference/configuration#sizes)) it starts nothing, serves originals and
  logs `disk.low`; `disk.ok` when space is back.

## Deploys

::: warning Deploys that delete the cache
`rsync --delete`, `git clean -fdx` or replacing the whole document root removes the `imagenext/` folder: the program,
`config.php`, the cache and the state. Exclude it (`rsync --exclude=/imagenext/`, `.gitignore` and
`git clean -e imagenext`). If only `cache/` is lost, originals are served and images are converted again on their next
request.
:::

## Status and logs

`imagenext.php?status` (with the token) shows counts, savings, free space, whether conversions are suspended and the
last log lines.
The log is `imagenext/.state/log/imagenext.log`, rotated by image/next; errors in `config.php` are logged
there too. Events: [Logging](../reference/logging). Look for `convert.failed` and `disk.low`.

`cache/` and `.state/` can always be rebuilt: leave them out of backups.

## Updating

Replace `imagenext.php`, `bin/` and `.htaccess` in `imagenext/` with the new release; keep `config.php`, `cache/` and
`.state/`. See [Upgrades and resets](../operations/upgrades).

## Removing

Remove the image/next block from `/public_html/.htaccess` first, then delete the `imagenext/` folder. In the other
order, image requests are rewritten to a missing `imagenext.php` and fail. See [Removing](../guide/install#removing).

## Troubleshooting

| Symptom | Cause |
|---|---|
| `?setup` says the binary cannot run | Executable bit lost on upload and PHP could not restore it (set `0755` with the FTP client), the file was uploaded in ASCII mode (upload `bin/` again in binary mode), or the host mounts home directories `noexec`. Use CGI if it allows that. |
| `?setup` says there is no binary for this host | The host is neither Linux x86_64 / aarch64 nor FreeBSD amd64, or `bin/<platform>/` was not uploaded. |
| An image replaced under the same name still shows the old picture | With `'serve' => 'direct'` its old variant is sent until it is converted again: click *Convert now*, or set up cron ([Conversion](#conversion)). With `php`, the browser may still hold the old picture in its cache: reload. |
| Originals only for a while after uploading `config.php` | The conversion settings changed and the cache is being rebuilt ([Changing settings](./configuration#changing-settings)); `?status` shows the progress. If it stays, look for `config.stale` errors in the log (they are retried every 5 minutes). |
| Pages with many images load slowly, or `503` / `508` errors on images | The host's limit on concurrent PHP processes is reached, since each image request runs PHP. Use `'serve' => 'direct'` and cron ([Serving](./configuration#serve)). |
| `/imagenext/.state/…` can be downloaded | `imagenext/.htaccess` was not uploaded (FTP clients may hide dot files). `?setup` checks it. |
| Nothing is ever converted | `proc_open` / `exec` disabled and no cron. Set up cron or CGI. |
| 500 on image URLs | `mod_rewrite` missing, or the block was pasted after a CMS's rules. |
| Always the original, and `config` errors in the log | `config.php` has a syntax error or an unknown key. Fix it; `?setup` shows the message. |
| `open_basedir restriction` in the log | Add the `imagenext/` folder to `open_basedir`, or ask the host. |
| Nothing is converted any more, `disk.low` in the log | Less free space than `min_free`; free space or lower it. |
| Everything is the original again after a deploy | The deploy deleted `imagenext/` or `imagenext/cache/` ([Deploys](#deploys)). |

More in the common [Troubleshooting](../operations/troubleshooting).
