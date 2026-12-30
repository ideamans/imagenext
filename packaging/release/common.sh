# Shared settings of the release scripts (sourced, not run). Every value can be overridden from the environment.
# shellcheck shell=bash

RELEASE_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
PACKAGING_DIR=$(cd "$RELEASE_DIR/.." && pwd)
REPO_DIR=$(cd "$PACKAGING_DIR/.." && pwd)

# Work tree of the release (source tarballs, binaries, staging). Must be under $HOME: colima shares only $HOME.
REL_WORK=${REL_WORK:-$HOME/.cache/imagenext-release}
# Input tree of the site generator (packaging/pkgsite/README.md, "Input layout").
PKGSITE_IN=${PKGSITE_IN:-$HOME/.cache/imagenext-pkgsite/in}
PKGSITE_OUT=${PKGSITE_OUT:-$HOME/.cache/imagenext-pkgsite/out}

# Build hosts (docs: packaging/release/README.md). They are the maintainers' machines, so they are not in the
# repository: set them in the environment or in $IMAGENEXT_HOSTS (default ~/.config/imagenext/hosts.env), e.g.
#   AMD64_HOST=builder-amd64          # Linux amd64: docker with the builder images (an ssh host)
#   FREEBSD_HOST=root@freebsd-builder # FreeBSD amd64: native cargo, pkg create
#   WINDOWS_HOST=user@windows-builder # Windows x64: native cargo with MSVC
IMAGENEXT_HOSTS=${IMAGENEXT_HOSTS:-$HOME/.config/imagenext/hosts.env}
# shellcheck disable=SC1090
[ -f "$IMAGENEXT_HOSTS" ] && . "$IMAGENEXT_HOSTS"
AMD64_HOST=${AMD64_HOST:-}
FREEBSD_HOST=${FREEBSD_HOST:-}
WINDOWS_HOST=${WINDOWS_HOST:-}
# need_host NAME: stops with a hint when a build host is not set.
need_host() { [ -n "${!1:-}" ] || { echo "${0##*/}: set $1 (environment or $IMAGENEXT_HOSTS)" >&2; exit 1; }; }
# The amd64 builder may share its machine with other work: keep docker and cargo small there.
AMD64_CPUS=${AMD64_CPUS:-6}
ARM64_CPUS=${ARM64_CPUS:-4}
FREEBSD_JOBS=${FREEBSD_JOBS:-4}
# Every FreeBSD package is made once per ABI from the same files, built on the oldest major release listed here
# (FREEBSD_HOST): a newer FreeBSD runs programs and modules built on an older one, not the other way round.
FREEBSD_PKG_ABIS=${FREEBSD_PKG_ABIS:-"FreeBSD:14:amd64 FreeBSD:15:amd64"}
NFPM_IMAGE=${NFPM_IMAGE:-goreleaser/nfpm:v2.41.1}
MUSL_IMAGE=${MUSL_IMAGE:-imagenext-build/static-musl}

MAINTAINER=${MAINTAINER:-"image/next <packages@imagenext.net>"}
HOMEPAGE=${HOMEPAGE:-https://imagenext.net/}

export COPYFILE_DISABLE=1 # macOS tar: no ._ AppleDouble files

die() { echo "${0##*/}: $*" >&2; exit 1; }
log() { echo "==> ${0##*/}: $*" >&2; }

# ssh without prompts. Windows is not in known_hosts: keep its key in the work tree.
ssh_() {
  local h=$1; shift
  [ -n "$h" ] || die "a build host is not set: AMD64_HOST / FREEBSD_HOST / WINDOWS_HOST (environment or $IMAGENEXT_HOSTS)"
  ssh -o BatchMode=yes -o ConnectTimeout=20 "$h" "$@"
}
ssh_win() {
  need_host WINDOWS_HOST
  mkdir -p "$REL_WORK"
  ssh -o BatchMode=yes -o ConnectTimeout=20 -o UserKnownHostsFile="$REL_WORK/known_hosts.windows" \
    -o StrictHostKeyChecking=accept-new "$WINDOWS_HOST" "$@"
}

# Full commit id of a revision (default HEAD) and its short form, used to name the work directories.
rev_id() { git -C "$REPO_DIR" rev-parse --verify "${1:-HEAD}^{commit}"; }
short() { echo "${1:0:12}"; }

# The version a crate has at a revision (crates/<crate>/Cargo.toml).
crate_version() {
  git -C "$REPO_DIR" show "$1:crates/$2/Cargo.toml" | awk -F'"' '/^version *=/{print $2; exit}'
}

# Platforms: <os>_<arch> as in the archive names.
ALL_PLATFORMS="linux_amd64 linux_arm64 freebsd_amd64 windows_amd64 darwin_arm64"
# Every module build of a release (build-modules.sh): each distribution's Apache and nginx, amd64 and arm64, FreeBSD.
ALL_MODULE_TARGETS="apache/debian12 apache/debian13 apache/ubuntu2204 apache/ubuntu2404
  apache/alma8 apache/alma9 apache/alma10 apache/al2023 apache/freebsd nginx/freebsd
  apache/debian13@arm64 apache/ubuntu2404@arm64 apache/alma10@arm64 apache/al2023@arm64
  nginx/debian-bookworm nginx/debian-trixie nginx/ubuntu-jammy nginx/ubuntu-noble
  nginx/almalinux-8 nginx/almalinux-9 nginx/almalinux-10 nginx/amazonlinux-2023
  nginx/debian-trixie@arm64 nginx/ubuntu-noble@arm64 nginx/almalinux-10@arm64 nginx/amazonlinux-2023@arm64"
exe_name() { case "$1" in windows_*) echo "$2.exe" ;; *) echo "$2" ;; esac; }

# Unpack the source tarball <src> on <host> as <dir>/src/<commit12>/imagenext unless it is there. Safe when several
# builds start at once: each unpacks into its own temporary directory, the first rename wins.
remote_src() { # <ssh function> <host> <dir> <commit12> <tarball>
  "$1" "$2" "test -d $3/src/$4" < /dev/null && return 0
  "$1" "$2" "mkdir -p $3/src && t=\$(mktemp -d $3/src/.x.XXXXXX) && tar -xzf - -C \$t &&
    if [ -d $3/src/$4 ]; then rm -rf \$t; else mv \$t $3/src/$4 || rm -rf \$t; fi" < "$5"
}
