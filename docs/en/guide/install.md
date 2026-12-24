---
title: "Installation"
description: "image/next packages for Linux, FreeBSD, macOS and Windows: apt, dnf and pkg repositories at pkg.imagenext.net, the AUR, Homebrew, winget, Chocolatey, Scoop, an install script and archives."
---

# Installation

image/next runs on Linux, FreeBSD and Windows, and is installed with each platform's package manager. macOS (arm64)
gets the programs too, for development and testing: it is not a production platform.
The packages come first from channels the project runs itself (the apt, dnf and FreeBSD pkg repositories at
**pkg.imagenext.net**, a Homebrew tap and a Scoop bucket) and from public catalogs that accept a manifest (the AUR,
winget, Chocolatey). The install script and archives cover shared hosting and everything else. On every release, CI
builds and signs the repositories and archives and publishes them as static files.

## Packages

| Form | Debian, Ubuntu (apt) | RHEL-compatible (dnf) | FreeBSD (pkg) | macOS (Homebrew; testing) | Windows | Other |
|---|---|---|---|---|---|---|
| [Batch](../batch/) | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | AUR, script, archive |
| [PHP](../php/) | — | — | — | — | — | Archive (zip) |
| [Watch](../watch/) | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | AUR, script, archive |
| [Apache module](../apache-module/) | `libapache2-mod-imagenext` | `mod_imagenext` | `ap24-mod_imagenext` | — | — | — |
| [nginx module](../nginx-module/) | `libnginx-mod-http-imagenext` | `nginx-module-imagenext` | Archive | — | — | — |
| [Web server](../server/) | `imagenext-server` | `imagenext-server` | `imagenext-server` | `imagenext-server` | `imagenext-server` | AUR, script, archive |

- **PHP** is a zip you upload to the site: shared hosting has no package manager. There is no Composer package.
- **The Apache module** on FreeBSD is built against the ports' `apache24`.
- **The nginx module** is pinned to the distribution's nginx version. A dynamic nginx module must match the exact nginx
  version it is loaded into, and FreeBSD has two package branches (quarterly and latest), so on FreeBSD it is an archive
  for now; the goal is an option of the `www/nginx` port.
- The modules are not built for macOS and Windows.
- **macOS** packages are for trying image/next locally: `imagenext-watch` and `imagenext-server` run in the foreground
  there, without a service.

Every package works on its own. `imagenext-watch` and `imagenext-batch` do the same conversion and print the same web
server rules: install `imagenext-watch` where you can run a service, `imagenext-batch` where you cannot (shared hosting,
cron, deploy hooks). The modules bundle their converter (`/usr/libexec/imagenext/apache/imagenext-convert`, `…/nginx/imagenext-convert`; both modules can be installed together) and do
not need `imagenext-batch`; installing it next to a module adds `run`, `status`, `explain` and `reset`.

Open <https://pkg.imagenext.net/> in a browser to see every package, its versions, downloads and install commands.

## Package managers

| OS | Channel (first) | Goal: the platform's own repository |
|---|---|---|
| Debian, Ubuntu | apt repository at pkg.imagenext.net | Debian main (Ubuntu inherits it) |
| RHEL-compatible, Fedora | dnf repository at pkg.imagenext.net (el 8, 9, 10) | Fedora, then EPEL |
| Arch Linux | AUR (`imagenext-batch-bin`, `imagenext-watch-bin`, `imagenext-server-bin`) | — (the AUR is Arch's community channel) |
| FreeBSD 14, 15 | pkg repository at pkg.imagenext.net (`FreeBSD:<major>:<arch>`) | FreeBSD ports (`graphics/imagenext-batch`, …) |
| macOS 13 and later (testing only) | Homebrew tap `imagenext/tap` | — |
| Windows | `install.ps1` until the winget, Chocolatey (community repository) and Scoop bucket `imagenext/scoop-bucket` packages are published | Scoop extras |

Getting into a platform's own repository depends on that project's reviewers, so it has no date. Until a package is
accepted there, use the channel in the first column; once it is, either works. What a release publishes for those
reviewers (source archives, man pages, reproducible builds): [Distribution](../project/support#distribution).

## Supported platforms

| | Versions | Architectures |
|---|---|---|
| Debian | 12 (bookworm), 13 (trixie) | amd64, arm64 |
| Ubuntu | 22.04 (jammy), 24.04 (noble) | amd64, arm64 |
| RHEL-compatible (RHEL, Rocky Linux, AlmaLinux and others) | 8, 9, 10 | x86_64, aarch64 |
| Arch Linux | rolling | x86_64 |
| FreeBSD | 14, 15 | amd64, arm64 |
| macOS (development and testing only) | 13 and later | arm64 |
| Windows | 10, 11, Server 2019 and later | x64 |

`imagenext-watch`, `imagenext-batch` and `imagenext-server` are static binaries on Linux, so their archives also run on
Linux systems not listed here. The modules are built per distribution and web server version and support only the
platforms above.

Where programs, configuration, site directories, services and logs go on each OS, and which user runs image/next:
[Per operating system](../reference/configuration#per-operating-system).

## Debian and Ubuntu (apt)

Add the repository once; from then on, install and upgrade with `apt`.

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://pkg.imagenext.net/imagenext.asc | sudo tee /etc/apt/keyrings/imagenext.asc > /dev/null
. /etc/os-release
sudo tee /etc/apt/sources.list.d/imagenext.sources > /dev/null <<EOF
Types: deb
URIs: https://pkg.imagenext.net/apt
Suites: ${VERSION_CODENAME}
Components: main
Signed-By: /etc/apt/keyrings/imagenext.asc
EOF
sudo apt update
sudo apt install imagenext-batch
```

There is one suite per distribution release (`Suites` takes its code name, such as `bookworm` or `noble`).

## RHEL-compatible (dnf)

```sh
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install imagenext-batch
```

`imagenext.repo` contains the following; `$releasever` selects the repository for your OS version.

```ini
[imagenext]
name=image/next
baseurl=https://pkg.imagenext.net/rpm/el/$releasever/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://pkg.imagenext.net/imagenext.asc
```

## Arch Linux (AUR)

```sh
yay -S imagenext-batch-bin      # or any AUR helper; or git clone + makepkg -si
```

The `-bin` packages repackage the Linux archive from pkg.imagenext.net and check its checksum.

## FreeBSD (pkg)

Add the repository once; from then on, install and upgrade with `pkg`.

```sh
mkdir -p /usr/local/etc/pkg/repos /usr/local/etc/pkg/keys
fetch -o /usr/local/etc/pkg/keys/imagenext.pub https://pkg.imagenext.net/freebsd/imagenext.pub
cat > /usr/local/etc/pkg/repos/imagenext.conf <<'CONF'
imagenext: {
  url: "https://pkg.imagenext.net/freebsd/${ABI}",
  signature_type: "pubkey",
  pubkey: "/usr/local/etc/pkg/keys/imagenext.pub",
  enabled: yes
}
CONF
pkg update
pkg install imagenext-batch
```

`${ABI}` selects the repository for your release and architecture (`FreeBSD:14:amd64`, `FreeBSD:15:aarch64`, …).
The Apache module is `ap24-mod_imagenext`; the nginx module is an [archive](#archives) for now.

As with the `apache24` port, `imagenext-watch` and `imagenext-server` install their rc.d scripts, disabled until you
enable them in `rc.conf`, and a `.toml.sample` configuration to copy:
[FreeBSD services](../reference/configuration#freebsd-services).

## macOS (Homebrew)

```sh
brew install imagenext/tap/imagenext-batch
```

The tap is added on the first install. Programs go to `$(brew --prefix)/bin` (`/opt/homebrew/bin`). The tap has
`imagenext-batch`, `imagenext-watch` and `imagenext-server`, to try them locally; run `imagenext-watch` and
`imagenext-server` in the foreground (there is no service on macOS).

## What the packages install

| | Location |
|---|---|
| Programs | `/usr/bin/imagenext-watch`, `/usr/bin/imagenext-batch`, `/usr/bin/imagenext-server` |
| Configuration | `/etc/imagenext/watch.toml`, `/etc/imagenext/batch.toml`, `/etc/imagenext/server.toml` (never overwritten by an upgrade). The modules are configured in Apache / nginx |
| Cache and state | `/var/lib/imagenext/` (root, `0755`), with one directory per site, `/var/lib/imagenext/<site>/`, shared by every package on that site. Watch and batch keep only the state there; their variants go to `<root>/imagenext` ([defaults](../reference/configuration#defaults-per-form)) |
| Services | `imagenext-watch.service` and `imagenext-server.service`, disabled, run as [the web server's user](../reference/configuration#service-user) (`www-data` on Debian / Ubuntu, `apache` on RHEL-compatible systems) |
| Modules | The distribution's Apache or nginx module directory and the configuration that loads it |

These are the Linux locations. FreeBSD, macOS and Windows use their own
([Per operating system](../reference/configuration#per-operating-system)), for example `/usr/local/etc/imagenext`,
`/var/db/imagenext` and the rc.d scripts `imagenext_watch` / `imagenext_server` on FreeBSD. The Linux and FreeBSD
packages ship the service; `service install` is only for archives and Windows, whose package managers install the
program alone.

A site's directory is created with root privileges the first time and handed to the user that converts, the web
server's user: by a module's master process at start-up, by the unit or rc.d script of `imagenext-watch` and
`imagenext-server` before the program starts, by `service install`, or by `imagenext-batch` run as root.

Installing does not start any service. Write the configuration first, then enable and start it:

```sh
sudo systemctl enable --now imagenext-watch          # Linux (or imagenext-server)
sysrc imagenext_watch_enable=YES && service imagenext_watch start   # FreeBSD
```

On Windows and with an archive, register it first with `service install`.

## SELinux {#selinux}

On RHEL-family systems the module and server packages (`mod_imagenext`, `nginx-module-imagenext`,
`imagenext-server`) also install an SELinux policy module; `imagenext-batch` and `imagenext-watch` need none. It labels
`/var/lib/imagenext` (`imagenext_var_lib_t`), lets the web server (the `httpd_t` domain: Apache, nginx, PHP) write
there, and labels `imagenext-server`'s default port 8090 (`imagenext_port_t`) so that the web server may connect to it.
Loading it takes 10–20 seconds during the install, while dnf seems to stand still. Nothing needs to be done while the
directories and the port stay in their defaults.

A `cache_dir` or `state_dir` you move elsewhere must get the same label, `imagenext_var_lib_t`. `semanage` is in
`policycoreutils-python-utils`, which minimal installations lack:

```sh
sudo dnf install policycoreutils-python-utils
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`check` reports SELinux denials as the likely cause when a directory cannot be written. See
[Troubleshooting](../operations/troubleshooting#selinux-denies-access).

## Windows

The winget, Chocolatey and Scoop packages are not published yet. Until they are, install with the script, in a
PowerShell **run as administrator**:

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

It verifies the checksum, installs to `%ProgramFiles%\imagenext` (writable by administrators only, like every program
a service runs) and adds that folder to the machine's PATH. Open a new PowerShell afterwards. The examples in this
manual call the programs by name (`imagenext-batch`).

Once published, the package managers will install the same archive:

```powershell
winget install imagenext.imagenext-batch
choco install imagenext-batch
scoop bucket add imagenext https://github.com/imagenext/scoop-bucket; scoop install imagenext/imagenext-batch
```

Install `imagenext-watch` and `imagenext-server` the same way, then register them as services:
[watch](../watch/operations#the-service), [server](../server/operations#running-as-a-service).

## Install script

On shared hosting without root, and on systems without one of the package managers above, the script fetches the
archive for your OS and architecture, verifies its checksum and extracts it. It does not add a repository.

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
# without root, choose where to put it
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --dir "$HOME/bin"
# a specific version
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --version 1.4.0
```

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

The default location is `/usr/local/bin` as root and `~/.local/bin` otherwise; `install.ps1` uses
`%ProgramFiles%\imagenext` as administrator. To read the script before running it,
use `curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | less`.

## Versions

Every package is released together, at one version: image/next 1.4.0 is `imagenext-batch` 1.4.0, `imagenext-server`
1.4.0 and so on, even for a package that did not change in that release. One set of release notes covers them all
(GitHub releases tagged `v1.4.0`). Packages that share a cache need not be upgraded at the same time: what they must
agree on is the cache layout, not the version.

`version` shows what a package is built from, including the [cache layout](../operations/upgrades#sharing-a-cache)
it reads and writes:

```text
$ imagenext-batch version
imagenext-batch 1.0.1
core 1.0.1, cache layout 3
libwebp 1.6.0, libavif 1.4.1, aom 3.13.2
```

These are the bundled encoders. A package built with the system's libraries instead, as a distribution's own package
may be, prints those libraries' versions: see [Distribution](../project/support#distribution).

## Archives

Archives are at `https://pkg.imagenext.net/download/<package>/<version>/`, and the same files are attached to the
package's GitHub release.

```text
https://pkg.imagenext.net/download/
├── imagenext-batch/
│   ├── latest/                                   → the newest version
│   └── 1.4.0/
│       ├── imagenext-batch_1.4.0_linux_amd64.tar.gz
│       ├── imagenext-batch_1.4.0_linux_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_freebsd_amd64.tar.gz
│       ├── imagenext-batch_1.4.0_freebsd_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_darwin_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_windows_amd64.zip
│       ├── imagenext-batch_1.4.0_amd64.deb      ← for servers without internet access
│       ├── imagenext-batch-1.4.0-1.x86_64.rpm
│       ├── imagenext-batch-v1.4.0-src.tar.gz    ← source, builds offline
│       ├── SHA256SUMS
│       └── SHA256SUMS.asc
├── imagenext-watch/
├── imagenext-server/
├── imagenext-php/
└── nginx-module-imagenext/                      ← FreeBSD builds, one per nginx version
```

Verify the checksum and the signature of files you download by hand:

```sh
sha256sum --ignore-missing -c SHA256SUMS
gpg --verify SHA256SUMS.asc SHA256SUMS
```

## Signing key

Repository indexes, packages and `SHA256SUMS` are signed with one key, published at
`https://pkg.imagenext.net/imagenext.asc`. The FreeBSD pkg repository is signed in pkg's own format; its public key is
`https://pkg.imagenext.net/freebsd/imagenext.pub`.

| Key | Fingerprint |
|---|---|
| OpenPGP (`imagenext.asc`, "image/next packages", expires 2028-12-19) | `0038 487C AFB5 3C19 5CBE 25E9 3B9B 88E0 90BF 00CE` |
| FreeBSD pkg (`imagenext.pub`, SHA-256 of the DER public key) | `46fc834be8c3452b9fd35bec4087fc7f9bc8aa53297baa3ce421f69988f43d38` |

Before a key expires, a new key is published at the same URL and announced in the release notes.

## Upgrading

```sh
sudo apt update && sudo apt upgrade     # Debian, Ubuntu
sudo dnf upgrade                        # RHEL-compatible
pkg upgrade                             # FreeBSD
brew upgrade                            # macOS
```

```powershell
# Windows: run install.ps1 again (once published: winget upgrade / choco upgrade / scoop update)
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

Packages that share a cache, such as a module and `imagenext-batch`, need not be on the same version; they work
together while they use the same cache layout ([Sharing a cache](../operations/upgrades#sharing-a-cache)). To pin a
version, use `apt install imagenext-batch=1.4.0-1` or `dnf install imagenext-batch-1.4.0`.
To let the operating system's automatic updates (unattended-upgrades, dnf-automatic) install image/next, see
[Automatic updates](../operations/upgrades#automatic-updates).
See [Upgrades and resets](../operations/upgrades) for what an upgrade changes.

## Removing

```sh
sudo apt remove imagenext-batch      # apt purge also removes the configuration
sudo dnf remove imagenext-batch
pkg delete imagenext-batch           # FreeBSD
brew uninstall imagenext-batch       # macOS
```

Removing a package leaves the cache and state directories (variants and records) in place. To remove image/next from a
site, go in this order:

1. Remove the web server rules (the generated rules, `ImageNext Off`, the `imagenext { }` block, or PHP's rewrite
   block) and reload the web server.
2. Stop and disable the service (`systemctl disable --now imagenext-watch` or `imagenext-server`; on FreeBSD
   `service imagenext_watch stop` and `sysrc -x imagenext_watch_enable`), or remove the cron line of
   `imagenext-batch`, then remove the package. With an archive or on Windows, `service uninstall` removes the
   service.
3. Delete `cache_dir` and `state_dir` (on Linux, for example `<root>/imagenext` and `/var/lib/imagenext/<site>`).

In the reverse order, rules point at deleted files (harmless for rules that check existence, but confusing), or a
module converts into a directory that was removed.
