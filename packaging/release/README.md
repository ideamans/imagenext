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
| `bump.sh <version>` | Every package's version (crates, their dependencies, the nginx module, PHP's `INX_VERSION`) and the lock files |
| `check-version.sh <version> [rev]` | Refuses a revision where a package prints another version, or the CHANGELOG has no `## <date>: <version>` |
| `release-all.sh [--rev] [--no-publish] [--no-verify] <version>` | All of the below for every package: builds in parallel, packages, publishes, verifies |
| `verify.sh <package>...` | The manual's apt / dnf commands on clean containers, then where the files went |
| `verify-all.sh` | `verify.sh` for the programs and both modules (deb and rpm names) on `$AMD64_HOST` |
| `tag.sh <version> [rev]` | Tag `v<version>`, push it, GitHub release with the CHANGELOG section |

## Build hosts

| Platform | Where | How |
|---|---|---|
| `linux_amd64` | `$AMD64_HOST` | `imagenext-build/static-musl` in docker, `--cpus $AMD64_CPUS` (default 6: the host may share its machine) |
| `linux_arm64` | this Mac (colima) | the same image, built here |
| `freebsd_amd64` | `$FREEBSD_HOST` (FreeBSD 14.5) | native cargo; `pkg create` and `pkg repo` also run there |
| `windows_amd64` | `$WINDOWS_HOST` | native cargo inside `vcvars64.bat` (otherwise CMake picks Strawberry Perl's MinGW gcc) |
| `darwin_arm64` | this Mac | native cargo (archives only; Homebrew is not done here) |
| modules | `$AMD64_HOST` (amd64), this Mac (arm64) | Apache: `imagenext-build/module-{debian12,debian13,ubuntu2204,ubuntu2404,alma8,alma9,alma10,al2023}` (arm64 images on this Mac for debian13, ubuntu2404, alma10, al2023); nginx: `modules/nginx/build-in-container.sh` in the distribution's own image; FreeBSD on `$FREEBSD_HOST`: Apache with the ports' `apache24`, nginx with the pkg `nginx` (`modules/nginx/build-freebsd.sh`) |

Linux programs and the modules' converter are static musl binaries with LMDB on SysV semaphores
(`.cargo/config.toml`), so a module (glibc) and the converter share records.

## A release

Every package is released together at one version, also those that did not change (decided 2026-12-24): one
version to talk about, and no tooling to work out which packages a change reaches. 1.0.0 and 1.0.1 were tagged per
package (`<package>-v<version>`); from 1.0.2 the tag is `v<version>`.

```sh
R=packaging/release; V=1.0.2
$R/bump.sh $V                      # every version; then the CHANGELOG: "## Unreleased" becomes "## <date>: $V"
git commit -am "release $V" && git push   # through a PR, as any change; the release is built from the merged commit
$R/release-all.sh --rev <commit> $V      # builds, packages, publishes pkg.imagenext.net, verify-all.sh
$R/tag.sh $V <commit>                    # tag v$V and the GitHub release
```

`release-all.sh` stops before packaging when a build fails, and keeps the builds that finished (per commit in
`$REL_WORK`): rerun the failed one by hand (the commands below), then `release-all.sh` again. The steps it runs:

```sh
R=packaging/release; V=1.0.2; C=<commit>
for p in linux_amd64 linux_arm64 freebsd_amd64; do $R/build-bins.sh $p $C imagenext-batch imagenext-watch imagenext-server imagenext-convert; done
$R/build-bins.sh windows_amd64 $C imagenext-batch imagenext-watch imagenext-server
$R/build-bins.sh darwin_arm64 $C imagenext-batch imagenext-watch imagenext-server
$R/build-selinux.sh $C
. $R/common.sh; $R/build-modules.sh $C $ALL_MODULE_TARGETS
for p in imagenext-batch imagenext-watch imagenext-server; do $R/package.sh $p $V $C; done
$R/package-module.sh apache $V $C; $R/package-module.sh nginx $V $C; $R/package-php.sh $V $C
$R/publish.sh
$R/verify-all.sh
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
  conflict between packages installed and upgraded on their own); `%post` loads the copy with the highest `;; policy version`.
  Bump `policy_module(imagenext, <version>)` in `imagenext.te` whenever the policy changes.
- **Publishing the same version again with other contents**: `RELEASE=2` for package.sh / package-module.sh
  (deb and rpm `1.0.0-2`, FreeBSD `1.0.0_1`). Archive names carry only the version.
- The input tree (`$PKGSITE_IN`) holds every published version; the generator rebuilds the whole site from it. Take a
  package off the site by removing its directory there and running `publish.sh`.
- A Windows build interrupted halfway can leave a stale codec build script output (`webpmux` not found next time):
  delete `C:\inx-release\target\release\build\imagenext-codec` and build again.
- FreeBSD packages are built on 14.5 and packed once per ABI (`FREEBSD_PKG_ABIS`: `FreeBSD:14:amd64` and
  `FreeBSD:15:amd64`, the same files): a newer FreeBSD runs what an older one built, not the other way round. Until
  1.0.3 they were built on 15.2 and existed for 15 only. Never build on a newer major release than the oldest listed.
  `aarch64` is not built.
- Amazon Linux 2023 has its own rpm directory (`rpm/2023/`, see `../pkgsite/README.md`): the modules' AL2023 builds go
  there, static programs go to every EL release.
- **Old nginx (1.14 on EL8, 1.18 on Ubuntu 22.04, 1.20 on EL9, 1.22 on Debian 12)**: `modules/nginx/build.rs` turns
  off what nginx gained in 1.23 (`ngx_table_elt_t.next`); `build-in-container.sh` passes `--with-compat` only when
  the distribution's nginx was built with it (EL8's was not, and it is part of the module signature) and the old PCRE
  where nginx links libpcre, then makes the distribution's own nginx load the module (`nginx -t`) or fails the build.
