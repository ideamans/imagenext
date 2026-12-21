# pkgsite: the generator of pkg.imagenext.net

pkg.imagenext.net is a static site: apt, dnf and FreeBSD pkg repositories, archives, `install.sh` /
`install.ps1`, a page per package. No server runs; this directory turns a tree of release artifacts into the site,
signs it and copies it to the web server. The user-facing spec is `docs/en/guide/install.md`: every URL and
command there must work against the generated site.

`PROTOTYPE=1` turns the site into a test copy: a "Prototype" banner on every page, `noindex` and a `robots.txt`
that disallows everything (for a staging copy with test keys). The default is the release site.

## Files

| File | What |
|---|---|
| `Dockerfile`, `generate.sh` | The generator (Debian trixie: apt-ftparchive, createrepo_c, rpmsign, gpg). Rebuilds the whole output from the input on every run |
| `build.sh` | Builds the image and runs the generator with the input, output and key mounted |
| `freebsd-sign.sh` | Indexes and signs the FreeBSD repositories with `pkg repo` on a FreeBSD host over ssh |
| `deploy.sh` | rsync to the web server in two passes (payload first, then indexes and deletions) |
| `static/` | `install.sh`, `install.ps1`, `style.css` (copied as they are; the URL is rewritten when `SITE_URL` differs) |
| `vhost/default.conf` | nginx of the site (content types, autoindex, `$releasever` rewrite, noindex). Keep the live copy on the web server equal to it |
| `test/hello/` | `imagenext-hello` 0.0.1, a test package built with nfpm, to prove the pipeline |
| `test/verify.sh` | Runs the manual's commands in clean containers (Debian, Ubuntu, AlmaLinux, Amazon Linux) |

## Input layout

```text
<input>/
└── <package>/                       release package name = GitHub tag prefix (imagenext-batch, ...)
    ├── description                  optional, one line (else the deb's Description)
    └── <version>/                   every version that should stay available (the run rebuilds everything)
        ├── archives/                → download/<package>/<version>/ as they are
        │   ├── <package>_<version>_linux_amd64.tar.gz      install.sh picks _<os>_<arch>.tar.gz
        │   ├── <package>_<version>_windows_amd64.zip       install.ps1 picks _windows_<arch>.zip
        │   └── <package>-v<version>-src.tar.gz             anything else is served too
        ├── SHA256SUMS               optional; must match archives/ (checked), the served one is regenerated
        ├── deb/<suite>/*.deb        suite = bookworm | trixie | jammy | noble | any (= every suite)
        ├── rpm/<rel>/*.rpm          rel = 8 | 9 | 10 | 2023 (Amazon Linux) | any (= every release)
        └── freebsd/<ABI>/*.pkg      ABI = FreeBSD:14:amd64, FreeBSD:15:aarch64, ...
```

- **Static programs** (batch, watch, server) put one deb in `deb/any/` and one rpm per architecture in `rpm/any/`;
  those are also copied into `download/<package>/<version>/` ("for servers without internet access").
  **Modules** are built per distribution and web server version: put each in its own `deb/<suite>/` or `rpm/<rel>/`;
  they are in the repositories only.
- Architectures come from the packages themselves (deb `Architecture`, rpm `%{ARCH}`); `all` / `noarch` go to every
  architecture. Control fields (Depends, Conflicts, ...) are indexed as they are in the .deb.
- rpm packages are **signed by the generator** (`rpmsign --addsign`, the same key as the indexes) because the repo file
  sets `gpgcheck=1`. A signed rpm differs from the input file, so the served `SHA256SUMS` is computed after signing.
- `latest` is a symlink to the highest version by `sort -V`.

### Advisories (`<input>/.advisories/*.txt`)

One file per release that fixes something, kept for good (the run rebuilds everything). They become `updateinfo.xml`
in every dnf repository that holds one of the listed packages at that version, so that `dnf upgrade --security` and
dnf-automatic with `upgrade_type = security` install a security release. Header lines, a blank line, the description:

```text
id: INX-2027-0001
type: security                 security | bugfix | enhancement
severity: Important            security only: Critical | Important | Moderate | Low
issued: 2027-01-15
title: imagenext-convert: out-of-bounds read in the GIF decoder
version: 1.0.1                 the version that fixes it
packages: imagenext-batch imagenext-watch imagenext-server mod_imagenext nginx-module-imagenext

What was wrong, who is affected, what to do.
```

`packages` are rpm names. apt has no such classification: unattended-upgrades selects by origin
(`origin=image/next`, docs `operations/upgrades`), so it takes every image/next release.

## Output layout

```text
/index.html, /packages/<package>/      package list and per-package pages (install commands, versions, files)
/imagenext.asc                         OpenPGP public key (apt, dnf, rpm, SHA256SUMS)
/install.sh, /install.ps1, /robots.txt
/apt/dists/<suite>/{InRelease,Release,Release.gpg}, main/binary-{amd64,arm64}/Packages{,.gz,.xz}
/apt/pool/<suite>/main/<deb name>/*.deb
/rpm/imagenext.repo
/rpm/el/<rel>/<arch>/{Packages/*.rpm, repodata/repomd.xml{,.asc}}     rel 8 9 10 2023, arch x86_64 aarch64
/freebsd/imagenext.pub                  pkg's RSA public key
/freebsd/<ABI>/{All/*.pkg, meta.conf, packagesite.pkg, data.pkg, ...}
/download/<package>/<version>/{archives, *.deb, *.rpm, SHA256SUMS, SHA256SUMS.asc, index.html}
/download/<package>/latest -> <version>
```

Every apt suite and EL release is indexed and signed even when empty, so adding the repository never fails on a
distribution that has no package yet. FreeBSD is the exception: `pkg repo` refuses a directory without packages, so
an ABI without packages has no catalog and `pkg update` fails there until something is built for it.
Directories without an `index.html` are listed by nginx (`autoindex`).

### `$releasever`

dnf does not always expand `$releasever` to a major version: Amazon Linux 2023 gives `2023.<n>.<date>`
(e.g. `2023.12.20261209`), RHEL with a release lock gives `9.4`. The vhost rewrites
`/rpm/el/(2023|8|9|10).<anything>/` to `/rpm/el/<major>/`. `el/2023` (Amazon Linux 2023) is a release of its own:
static programs (`rpm/any`) go there as to every EL release, and the modules put their Amazon Linux build in
`rpm/2023/` (its httpd and nginx differ from el9's). `EL_ALIASES="2023:9"` would serve it from el9 instead (a link).

## Signing keys

| Key | Signs | Public half |
|---|---|---|
| OpenPGP RSA 4096 ("image/next packages", see `fingerprint`) | apt `InRelease` / `Release.gpg`, dnf `repomd.xml.asc`, rpm packages, `SHA256SUMS.asc` | `/imagenext.asc` |
| RSA 4096 PEM (pkg's `pubkey` signature type) | FreeBSD repositories (`pkg repo`) | `/freebsd/imagenext.pub` |

FreeBSD's pkg does not use OpenPGP, so it has its own key; the manual already publishes it separately.
The generator reads `$PKGSITE_KEYS` (default `~/.local/share/imagenext-pkg`, mode 700, outside any repository):
`signing-key.asc` (armored secret key, passphrase-protected), `passphrase`, `freebsd-pkg.key`, `freebsd-pkg.pub`.
The master copy belongs in the project's secret store, not only on one machine. The key is imported into a temporary keyring inside the container for each run.

To make new keys (when a key expires or must be replaced):

```sh
K=~/.local/share/imagenext-pkg; mkdir -p -m 700 $K/gnupg; cd $K
(umask 077; openssl rand -base64 33 | tr -d '\n' > passphrase)
GNUPGHOME=$K/gnupg gpg --batch --pinentry-mode loopback --passphrase-file passphrase \
  --quick-gen-key "image/next packages <packages@imagenext.net>" rsa4096 sign 1y
GNUPGHOME=$K/gnupg gpg --list-keys --with-colons | awk -F: '/^fpr/{print $10; exit}' > fingerprint
(umask 077; GNUPGHOME=$K/gnupg gpg --batch --pinentry-mode loopback --passphrase-file passphrase \
  --armor --export-secret-keys "$(cat fingerprint)" > signing-key.asc)
(umask 077; openssl genrsa -out freebsd-pkg.key 4096) && openssl rsa -in freebsd-pkg.key -pubout -out freebsd-pkg.pub
```

## Publishing

```sh
cd packaging/pkgsite
./build.sh  ~/.cache/imagenext-pkgsite/in ~/.cache/imagenext-pkgsite/out   # generate and sign (docker)
./freebsd-sign.sh ~/.cache/imagenext-pkgsite/out root@<freebsd-host>       # pkg repo on FreeBSD (after every build)
./deploy.sh ~/.cache/imagenext-pkgsite/out                                 # rsync to the web server
ssh "$AMD64_HOST" 'bash -s' < test/verify.sh                                         # the manual's commands, clean containers
# ONLY="trixie al2023" limits verify.sh to some checks; FreeBSD is checked by hand on the FreeBSD host
```

- Input and output must be visible to docker; with colima that means under `$HOME`.
- `deploy.sh` warns when a FreeBSD directory is not signed yet (pkg update would fail there).
- Settings pass through `build.sh` as environment variables: `SUITES`, `DEB_ARCHES`, `EL_RELEASES`, `RPM_ARCHES`,
  `EL_ALIASES`, `FREEBSD_ABIS`, `SITE_URL` (another host for a staging copy), `PROTOTYPE`, `SOURCE_DATE_EPOCH`
  (fixes the rpm repository timestamps).
- Hosting: an nginx container serving `html/` with `vhost/default.conf`, behind a gateway with the `*.imagenext.net`
  certificate (`PKGSITE_DEST` is the rsync target).
- The web server caches open files for up to 2 minutes: a check right after a deploy may see old files.

## The test package

```sh
test/hello/build.sh ~/.cache/imagenext-pkgsite/in                 # nfpm in docker: deb (trixie, noble amd64), rpm (el9, el10 x86_64), archives
test/hello/build-freebsd.sh ~/.cache/imagenext-pkgsite/in root@<freebsd-host>   # optional: the FreeBSD pkg
```

It installs `/usr/bin/imagenext-hello` (`/usr/local/bin` on FreeBSD) and depends on `jq`, to show that dependencies
reach the indexes. It was taken off the site (2026-12-16) once the real packages were published (`../release/`).
Remove `<input>/imagenext-hello` and rerun build, freebsd-sign and deploy to take it off the site.
