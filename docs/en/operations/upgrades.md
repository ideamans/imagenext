---
title: Upgrades and resets
description: What happens on upgrades, when conversion settings change, and how to reset the cache.
---

# Upgrades and resets

## Upgrading image/next

Upgrade with the package manager you installed with ([Installation](../guide/install#upgrading)).
Existing variants usually stay valid across upgrades. A release that changes the cache layout, or adds a setting
that changes conversion results says so in its notes;
`imagenext-batch check` then reports that a reset is needed. imagenext-watch, imagenext-server, PHP and the
modules' converter reset and convert again by themselves; with `imagenext-batch`, run `reset` and then `run`.

Encoder upgrades (libwebp, libavif, aom) do not convert existing variants again. Reset if you want them
re-encoded.

## Automatic updates {#automatic-updates}

An image/next release can carry security fixes. The operating system's automatic updates can install image/next too,
and no form needs a hand after an update:

| Form | After an update |
|---|---|
| Batch | The next run is the new version |
| Watch service, Web server | The package restarts the service (a stopped service is not started) |
| Apache module | The converter: from the next conversion. The module: the package reloads Apache gracefully |
| nginx module | The converter: from the next conversion. The module: the package loads it again with nginx's online upgrade |
| PHP | Not covered (replace the zip, [PHP upgrades](../php/operations#updating)) |

A module is loaded again only when the web server is running and its configuration passes the test; otherwise
nothing happens and the previous version keeps running (the warning is in the package manager's log).

### Debian and Ubuntu (unattended-upgrades)

By default unattended-upgrades installs only the distribution's security updates. Add the image/next repository:

```sh
sudo apt install unattended-upgrades
echo 'Unattended-Upgrade::Origins-Pattern { "origin=image/next"; };' |
  sudo tee /etc/apt/apt.conf.d/51imagenext-unattended-upgrades > /dev/null
sudo unattended-upgrade --dry-run --debug 2>&1 | grep -i imagenext   # check that it is included
```

apt repositories have no "security only" classification, so every image/next update is installed.

### RHEL-compatible (dnf-automatic)

```sh
sudo dnf install dnf-automatic
# set apply_updates = yes under [commands] in /etc/dnf/automatic.conf
sudo systemctl enable --now dnf-automatic.timer
```

The image/next repository marks security fixes in `updateinfo`, so `upgrade_type = security` and
`dnf upgrade --security` install image/next's security updates (check with `dnf updateinfo list`).
`upgrade_type = default` installs every update.

### FreeBSD

FreeBSD's `pkg` has no automatic updates. If cron runs `pkg upgrade -y`, follow it with
`service imagenext_watch restart` (watch service) or `service apache24 graceful` (Apache module):
FreeBSD packages do not restart services on upgrade.

### When nginx is upgraded

The nginx module loads only into the nginx version it was built for. An update that moves the distribution's nginx to
another version is kept back until the matching module is published
([nginx module operations](../nginx-module/operations#reloads-and-upgrades)). Security fixes that keep the version are
not held back.

## Sharing a cache

Each package is versioned and released on its own, so packages sharing one cache (a module with `imagenext-batch`,
for example) are usually on different versions. What they must agree on is the **cache layout**: how variants, marks
and records are named and written. Its version is in `<state_dir>/settings` and in each package's `version`.

- Packages that use the same cache layout work together, whatever their versions.
- The layout changes rarely, and only in a release whose notes say so. A package never migrates a cache by itself:
  the change takes effect with `imagenext-batch reset`, which writes the new layout.
- A package that finds a layout it does not know serves originals, converts nothing and logs `cache.layout`.
  Nothing wrong is ever served; upgrade that package to one that knows the layout.
- `imagenext-batch check` reports the layout of the cache and of the running package.

To let `imagenext-batch` maintain a module's cache (to `run`, `status`, `explain` or `reset` it), give it the
settings the module wrote ([How the settings reach the converter](../reference/configuration#how-the-settings-reach-the-converter)):

```sh
imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

Other combinations are kept compatible as far as possible.

## Changing conversion settings

The conversion settings (`policy`, `min_saving`, `extensions`, `icc`, `webp`, `avif` except `threads`) and the
limits (`max_pixels`, `max_frames`, `min_size`, `max_size`, `compare_inode`) change results
([Settings that require a reset](../reference/configuration#settings-that-require-a-reset)). image/next stores a hash
of them in `<state_dir>/settings`; after a change:

```text
$ imagenext-batch check
warning: the cache was built with other conversion settings; run `imagenext-batch reset`
```

Existing variants keep being served (they are still valid images) until you reset.
`imagenext-watch` does not wait: it logs `config.stale` when it starts with changed settings, resets the cache
itself and converts again in its first inventory ([Operations](../watch/operations#after-changing-settings)).
imagenext-server, the modules' converter and PHP (`imagenext.php` with its bundled converter) also reset and convert
again by themselves.

## Resetting

```sh
imagenext-batch reset          # shows what it removes and asks
imagenext-batch reset --yes
imagenext-batch run
```

`reset` removes the variants (`*.<image extension>.webp` / `.avif`) and their marks (`.none`) under `cache_dir`, and the
records under `state_dir`. Other files are left alone, so a cache directory that also holds site files loses
nothing else. Stop `imagenext-watch` and the daemons first. It checks the cache before removing anything; see
[Commands that change the system](../reference/system-changes).

During the reconversion, originals are served; nothing breaks.
