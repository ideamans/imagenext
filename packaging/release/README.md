# release: build and publish image/next's packages

Builds every package of a revision on its platforms, packages it and hands it to the site generator
(`../pkgsite/`, which signs and publishes pkg.imagenext.net). Every build starts from the source tarball of a
**commit** (`src.sh`, submodules included), so uncommitted changes never reach a release.

| Script | What |
|---|---|
| `common.sh` | Hosts, paths, limits (all overridable from the environment) |
| `src.sh [rev]` | Source tarball of a revision: `$REL_WORK/src/imagenext-<commit12>.tar.gz` |
| `build-bins.sh <platform> <rev> <crate>...` | Release binaries into `$REL_WORK/bin/<commit12>/<platform>/` |
| `build-modules.sh <rev> <kind>/<target>[@arch]...` | Apache / nginx modules per distribution, with a `BUILDINFO` naming the dependencies |
| `build-selinux.sh [rev]` | The SELinux policy (`packaging/files/selinux/`) as CIL, built in the AlmaLinux 10 module builder; the RHEL rpms of the modules and the server ship it |
| `package.sh <package> <version> [rev]` | imagenext-batch, -watch, -server: deb, rpm, FreeBSD pkg, archives, SHA256SUMS |
| `package-module.sh apache\|nginx <version> [rev]` | Module packages per distribution, the converter bundled at `/usr/libexec/imagenext/<apache\|nginx>/`; FreeBSD nginx: an archive per nginx version |
| `package-php.sh <version> [rev]` | `imagenext-php_<version>.zip` with the three static imagenext-batch binaries |
| `publish.sh` | `../pkgsite/build.sh`, `freebsd-sign.sh`, `deploy.sh` (`NO_DEPLOY=1` stops before the rsync) |
| `release.sh [--rev] [--platforms] [--no-publish] <pkg>=<ver>...` | build-bins + package + publish for the programs |
| `verify.sh <package>...` | The manual's apt / dnf commands on clean containers, then where the files went |

## Build hosts

| Platform | Where | How |
|---|---|---|
| `linux_amd64` | `$AMD64_HOST` | `imagenext-build/static-musl` in docker, `--cpus $AMD64_CPUS` (default 6: the host may share its machine) |
| `linux_arm64` | this Mac (colima) | the same image, built here |
| `freebsd_amd64` | `$FREEBSD_HOST` (FreeBSD 15.2) | native cargo; `pkg create` and `pkg repo` also run there |
| `windows_amd64` | `$WINDOWS_HOST` | native cargo inside `vcvars64.bat` (otherwise CMake picks Strawberry Perl's MinGW gcc) |
| `darwin_arm64` | this Mac | native cargo (archives only; Homebrew is not done here) |
| modules | `$AMD64_HOST` (amd64), this Mac (arm64) | Apache: `imagenext-build/module-{debian12,debian13,ubuntu2204,ubuntu2404,alma8,alma9,alma10,al2023}` (arm64 images on this Mac for debian13, ubuntu2404, alma10, al2023); nginx: `modules/nginx/build-in-container.sh` in the distribution's own image; FreeBSD on `$FREEBSD_HOST`: Apache with the ports' `apache24`, nginx with the pkg `nginx` (`modules/nginx/build-freebsd.sh`) |

Linux programs and the modules' converter are static musl binaries with LMDB on SysV semaphores
(`.cargo/config.toml`), so a module (glibc) and the converter share records.

## A release

```sh
R=packaging/release; V=1.0.0; C=<commit>
for p in linux_amd64 linux_arm64 freebsd_amd64; do $R/build-bins.sh $p $C imagenext-batch imagenext-watch imagenext-server imagenext-convert; done
$R/build-bins.sh windows_amd64 $C imagenext-batch imagenext-watch imagenext-server
$R/build-bins.sh darwin_arm64 $C imagenext-batch imagenext-watch imagenext-server
$R/build-selinux.sh $C
$R/build-modules.sh $C apache/debian12 apache/debian13 apache/ubuntu2204 apache/ubuntu2404 \
  apache/alma8 apache/alma9 apache/alma10 apache/al2023 apache/freebsd nginx/freebsd \
  apache/debian13@arm64 apache/ubuntu2404@arm64 apache/alma10@arm64 apache/al2023@arm64 \
  nginx/debian-bookworm nginx/debian-trixie nginx/ubuntu-jammy nginx/ubuntu-noble \
  nginx/almalinux-8 nginx/almalinux-9 nginx/almalinux-10 nginx/amazonlinux-2023 \
  nginx/debian-trixie@arm64 nginx/ubuntu-noble@arm64 nginx/almalinux-10@arm64 nginx/amazonlinux-2023@arm64
for p in imagenext-batch imagenext-watch imagenext-server; do $R/package.sh $p $V $C; done
$R/package-module.sh apache $V $C; $R/package-module.sh nginx $V $C; $R/package-php.sh $V $C
$R/publish.sh
ssh "$AMD64_HOST" 'bash -s -- imagenext-batch imagenext-watch imagenext-server' < $R/verify.sh
```

- **A release that fixes something** gets an advisory in `$PKGSITE_IN/.advisories/` before `publish.sh`
  (`../pkgsite/README.md`, Advisories): `type: security` makes it a security update for dnf (`dnf upgrade --security`,
  dnf-automatic). Write it for every security fix; the release notes say the same in prose.
- **Upgrading a module reloads the web server** (deb postinst, rpm `%posttrans` after an upgrade mark in `%pre`): Apache
  with a graceful reload, nginx with the online upgrade of its master (`invoke-rc.d nginx upgrade`, `nginx-upgrade`),
  because `nginx -s reload` keeps the module it loaded first. Both only when the server is running and its
  configuration passes the test. The converter needs nothing (started per conversion). Programs (`package.sh`)
  `try-restart` their service on upgrade.
- **SELinux**: each rpm of the modules and the server carries its own copy of `imagenext.cil` (one shared path would
  conflict between independently released packages); `%post` loads the copy with the highest `;; policy version`.
  Bump `policy_module(imagenext, <version>)` in `imagenext.te` whenever the policy changes.
- **Publishing the same version again with other contents**: `RELEASE=2` for package.sh / package-module.sh
  (deb and rpm `1.0.0-2`, FreeBSD `1.0.0_1`). Archive names carry only the version.
- The input tree (`$PKGSITE_IN`) holds every published version; the generator rebuilds the whole site from it. Take a
  package off the site by removing its directory there and running `publish.sh`.
- A Windows build interrupted halfway can leave a stale codec build script output (`webpmux` not found next time):
  delete `C:\inx-release\target\release\build\imagenext-codec` and build again.
- FreeBSD packages are built on 15.2, so they need 15.2's libc: release builds should come from the oldest supported
  15.x (a jail). `FreeBSD:14:*` and `aarch64` are not built.
- Amazon Linux 2023 has its own rpm directory (`rpm/2023/`, see `../pkgsite/README.md`): the modules' AL2023 builds go
  there, static programs go to every EL release.
- **Old nginx (1.14 on EL8, 1.18 on Ubuntu 22.04, 1.20 on EL9, 1.22 on Debian 12)**: `modules/nginx/build.rs` turns
  off what nginx gained in 1.23 (`ngx_table_elt_t.next`); `build-in-container.sh` passes `--with-compat` only when
  the distribution's nginx was built with it (EL8's was not, and it is part of the module signature) and the old PCRE
  where nginx links libpcre, then makes the distribution's own nginx load the module (`nginx -t`) or fails the build.
