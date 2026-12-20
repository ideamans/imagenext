#!/bin/sh
# Install an image/next program from its archive at pkg.imagenext.net.
#
#   curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- <package> [--dir DIR] [--version VERSION]
#
# Picks the archive for this OS and architecture, verifies it against the release's SHA256SUMS and copies the
# programs in it to DIR (default /usr/local/bin as root, ~/.local/bin otherwise). It does not add a repository.
# Everything runs from main, called on the last line: a download cut short runs nothing.
set -eu

BASE_URL=${IMAGENEXT_PKG_URL:-https://pkg.imagenext.net}

usage() {
  cat <<'EOF'
usage: install.sh <package> [--dir DIR] [--version VERSION]

  <package>          imagenext-batch, imagenext-watch, imagenext-server, ...
  --dir DIR          where to put the programs (default /usr/local/bin as root, ~/.local/bin otherwise)
  --version VERSION  a specific version (default: the latest)
EOF
}

err() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

main() {
  pkg=""
  dir=""
  version="latest"
  while [ $# -gt 0 ]; do
    case "$1" in
      --dir) [ $# -ge 2 ] || err "--dir needs a value"; dir=$2; shift 2 ;;
      --dir=*) dir=${1#--dir=}; shift ;;
      --version) [ $# -ge 2 ] || err "--version needs a value"; version=$2; shift 2 ;;
      --version=*) version=${1#--version=}; shift ;;
      -h | --help) usage; exit 0 ;;
      -*) usage >&2; err "unknown option $1" ;;
      *) [ -z "$pkg" ] || err "only one package at a time"; pkg=$1; shift ;;
    esac
  done
  [ -n "$pkg" ] || { usage >&2; exit 2; }
  case "$pkg" in *[!a-z0-9_.-]*) err "not a package name: $pkg" ;; esac
  case "$version" in *[!A-Za-z0-9_.+~-]*) err "not a version: $version" ;; esac

  case "$(uname -s)" in
    Linux) os=linux ;;
    FreeBSD) os=freebsd ;;
    Darwin) os=darwin ;;
    *) err "unsupported OS $(uname -s); on Windows use install.ps1" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=amd64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) err "unsupported architecture $(uname -m)" ;;
  esac

  if [ -z "$dir" ]; then
    if [ "$(id -u)" -eq 0 ]; then dir=/usr/local/bin; else dir="${HOME:?}/.local/bin"; fi
  fi

  case "$BASE_URL" in
    https://*) curl_tls="--proto =https --tlsv1.2"; wget_tls="--https-only" ;;
    *) curl_tls=""; wget_tls="" ;; # a local test server
  esac
  if command -v curl > /dev/null 2>&1; then
    # shellcheck disable=SC2086
    get() { curl $curl_tls -fsSL -o "$2" "$1"; }
  elif command -v wget > /dev/null 2>&1; then
    # shellcheck disable=SC2086
    get() { wget $wget_tls -q -O "$2" "$1"; }
  elif command -v fetch > /dev/null 2>&1; then
    get() { fetch -q -o "$2" "$1"; }
  else
    err "needs curl, wget or fetch"
  fi
  if command -v sha256sum > /dev/null 2>&1; then
    sha256() { sha256sum "$1" | awk '{print $1}'; }
  elif command -v shasum > /dev/null 2>&1; then
    sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
  elif command -v sha256 > /dev/null 2>&1; then
    sha256() { command sha256 -q "$1"; }
  else
    err "needs sha256sum, shasum or sha256"
  fi

  tmp=$(mktemp -d 2> /dev/null || mktemp -d -t imagenext)
  trap 'rm -rf "$tmp"' EXIT INT TERM

  url="$BASE_URL/download/$pkg/$version"
  get "$url/SHA256SUMS" "$tmp/SHA256SUMS" || err "no release $version of $pkg ($url/SHA256SUMS)"
  file=$(awk -v s="_${os}_${arch}.tar.gz" '{ n = $2; sub(/^\*/, "", n); if (substr(n, length(n) - length(s) + 1) == s) print n }' "$tmp/SHA256SUMS" | head -n 1)
  [ -n "$file" ] || err "$pkg $version has no archive for ${os}/${arch}"
  case "$file" in */* | .*) err "unexpected file name in SHA256SUMS: $file" ;; esac
  want=$(awk -v f="$file" '{ n = $2; sub(/^\*/, "", n); if (n == f) print $1 }' "$tmp/SHA256SUMS")

  printf 'Downloading %s\n' "$url/$file"
  get "$url/$file" "$tmp/$file" || err "download failed: $url/$file"
  got=$(sha256 "$tmp/$file")
  [ "$got" = "$want" ] || err "checksum mismatch for $file (expected $want, got $got)"
  printf 'Checksum OK (SHA256 %s)\n' "$got"

  mkdir "$tmp/x"
  tar -xzf "$tmp/$file" -C "$tmp/x"
  progs=$(find "$tmp/x" -type f -perm -u+x)
  [ -n "$progs" ] || err "no program in $file"

  mkdir -p "$dir" || err "cannot create $dir (run as root, or choose --dir)"
  [ -w "$dir" ] || err "cannot write to $dir (run as root, or choose --dir)"
  for p in $progs; do
    n=$(basename "$p")
    cp "$p" "$dir/.$n.new" && chmod 0755 "$dir/.$n.new" && mv -f "$dir/.$n.new" "$dir/$n"
    printf 'Installed %s\n' "$dir/$n"
  done

  case ":${PATH}:" in
    *":$dir:"*) ;;
    *) printf 'Note: %s is not on your PATH. Add it, for example: export PATH="%s:$PATH"\n' "$dir" "$dir" ;;
  esac
}

main "$@"
