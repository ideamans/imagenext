---
title: Troubleshooting
description: Common problems with image/next and how to find their cause.
---

# Troubleshooting

## Start here

```sh
imagenext-batch check --web-user www-data
imagenext-batch explain /img/photo.jpg --accept 'image/avif,image/webp'
curl -sI -H 'Accept: image/avif,image/webp' https://example.com/img/photo.jpg
```

FreeBSD has no `curl` in the base system: `pkg install curl` (`fetch` cannot send the `Accept` header).

## No variant is served

| Symptom | Cause |
|---|---|
| `explain` says `original; not converted yet` | No conversion ran. Run `imagenext-batch run`, or check that `imagenext-watch` / the daemon is running. |
| `explain` says `rejected` | The variant was not `min_saving` smaller. Expected for well-compressed or tiny images. |
| `explain` says variant, `curl` gets the original | The web server configuration is not active (configuration only), or the module is off for that location. |
| `Content-Type: application/octet-stream` | The web server does not know `.avif` / `.webp`; add the MIME types. |
| Modules: everything is the original, errors in the error log | The web server user cannot write the cache or state directory. See [Permissions](./#permissions). On RHEL-family systems, also see [SELinux](#selinux-denies-access). |
| Nothing converts, `disk.low` in the log | Free space is below `min_free`. See [Disk space is low](#disk-space-is-low). |

## An old image after replacing the original

Configuration-only forms serve a variant as long as its file exists. `imagenext-watch` replaces it seconds after the
change (check that the service runs); with the batch, run `imagenext-batch run` after deploying. Modules and daemons
check on every request.

## A browser gets AVIF it cannot display

A shared cache (CDN) does not vary on `Accept`. See [CDNs and Vary](../guide/cdn).

## `unsupported file system`

The cache or state directory is on NFS, SMB or another network file system. Use local directories.

## Conversion is slow or uses too much CPU

Use `policy = "webp"`, keep `jobs = 1`, or the AVIF `fast` preset. On shared hosting, convert
in short slices with `--max-time`. See [Avoiding high load](./#avoiding-high-load).

## `convert.failed` with `given up` {#given-up}

Converting this image ended with the process three times: usually the system ran out of memory (`journalctl -k | grep -i oom`), on
shared hosting a limit of the host. The original is served and the image is not tried again. Make the image smaller, lower
`max_pixels`, or give the server more memory; then replace the image, or rebuild the cache with `imagenext-batch reset`.
Changing a conversion setting also tries it again.

## SELinux denies access {#selinux-denies-access}

On RHEL-family systems, a module or PHP cannot write the cache, or cannot start the bundled converter, and the
audit log (`ausearch -m avc -ts recent`) shows denials. `check` reports SELinux denials as the likely cause. The
packages install a policy module for `/var/lib/imagenext` and the converter; a `cache_dir` or `state_dir` you moved
elsewhere must be labeled:

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

See [Installation](../guide/install#selinux).

## Disk space is low {#disk-space-is-low}

`disk.low` in the log means free space on the file system of `cache_dir` fell below `min_free` (default `"1GB"`):
nothing is converted and originals are served. `status` shows the free space. Free some space, or lower `min_free`;
conversions resume by themselves (`disk.ok`).

## A stale lock

`imagenext-batch run` exits with code `3` because a lock is held. If its holder crashed, nothing needs to be done:
a lock not refreshed for 5 minutes is taken over, and on the same host one whose process no longer exists is taken
over at once (`lock.stale` in the log). Do not delete `worker.lock` while a run or `imagenext-watch` is working.
See [Locks](../reference/cache-layout#locks).

## The record database is damaged

Serving goes on from the files (`store.error` in the log), but with a damaged database a module's worker process
may also crash: LMDB maps the file into memory. Check and reset:

```sh
imagenext-batch check          # reports a damaged database
imagenext-batch reset --yes    # removes variants, marks and records
imagenext-batch run            # or let requests convert again
```

To keep serving without the records meanwhile, set `records` to `off` (`records = "off"` in TOML).

## Windows: a variant could not be replaced

IIS or antivirus software held the file open. The writer retries a few times over a few seconds (`convert.retry`,
debug), then logs `convert.failed` and leaves it for the next request or inventory. Repeated failures for the same
file usually mean antivirus scans the cache: exclude `cache_dir` from real-time scanning.
