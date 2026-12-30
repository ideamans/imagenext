---
title: "Installation"
description: "Install imagenext-batch on Debian, Ubuntu, RHEL-compatible systems, FreeBSD, Windows or a shared host without root."
---

# Installation

You install one program, `imagenext-batch`. Pick your system below; each takes a minute.
Nothing starts running after the install: you decide when it converts (cron, a deploy, by hand).

## Debian and Ubuntu

Debian 12 and 13, Ubuntu 22.04 and 24.04 (amd64, arm64). Add the repository once, then install:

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

## RHEL, Rocky Linux, AlmaLinux, Amazon Linux

Versions 8, 9 and 10, and Amazon Linux 2023 (x86_64, aarch64):

```sh
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install imagenext-batch
```

## FreeBSD

FreeBSD 14 and 15 (amd64). As root:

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

## Windows

Windows 10, 11 and Server 2019 or later. In PowerShell **run as administrator**:

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

The program goes to `%ProgramFiles%\imagenext`, which is added to the PATH. Open a new PowerShell afterwards.

## Shared hosting and other systems

With SSH but no root, put the program in your home directory:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --dir "$HOME/bin"
```

This also works on other Linux systems and on macOS (to try image/next on your own machine). Without SSH at all,
see [Getting started](./get-started#shared-hosting-without-ssh).

## Check the install

```sh
imagenext-batch version
```

```text
imagenext-batch 1.0.3
core 1.0.3, cache layout 3
libwebp 1.6.0, libavif 1.4.1, aom 3.13.2
```

The packages also put a settings file in place for you to fill in: `/etc/imagenext/batch.toml`
(FreeBSD: `/usr/local/etc/imagenext/batch.toml`). Next: [Getting started](./get-started#configure).

## Upgrading

```sh
sudo apt update && sudo apt upgrade     # Debian, Ubuntu
sudo dnf upgrade                        # RHEL-compatible
pkg upgrade                             # FreeBSD
```

On Windows and shared hosting, run the same install command again. Your settings file is kept. After an upgrade,
run `imagenext-batch check`: if a release changed how images are converted, it tells you to run
`imagenext-batch reset`, then `run`.

## Removing

1. Remove the image/next rules from your web server and reload it.
2. Remove the cron line (or deploy step) that runs `imagenext-batch`.
3. Remove the program: `sudo apt remove imagenext-batch`, `sudo dnf remove imagenext-batch` or
   `pkg delete imagenext-batch` (on Windows and shared hosting, delete the file).
4. Delete the converted images, `<root>/imagenext`, and the state directory, `/var/lib/imagenext/<site>`.
   Your original images are never touched.
