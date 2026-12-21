#!/bin/sh
# Assembles imagenext-php_<version>.zip from php/imagenext/ and the bundled imagenext-batch binaries.
#
#   php/build.sh --version 1.0.1 \
#     --linux-amd64 path/to/imagenext-batch --linux-arm64 path/to/imagenext-batch \
#     --freebsd-amd64 path/to/imagenext-batch [--out dir] [--allow-missing]
#
# The binaries are built elsewhere (static musl for Linux, a FreeBSD build for FreeBSD); this script only checks
# them with file(1) and packs them. --allow-missing builds a zip without the binaries not given (local tests only).
# Output: <out>/imagenext-php_<version>.zip and its .sha256 (default out: target/php/dist).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
version=''
out="$repo/target/php/dist"
allow_missing=0
linux_amd64=''
linux_arm64=''
freebsd_amd64=''

while [ $# -gt 0 ]; do
  case $1 in
    --version) version=$2; shift 2 ;;
    --linux-amd64) linux_amd64=$2; shift 2 ;;
    --linux-arm64) linux_arm64=$2; shift 2 ;;
    --freebsd-amd64) freebsd_amd64=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --allow-missing) allow_missing=1; shift ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
[ -n "$version" ] || { echo "--version is required" >&2; exit 2; }
case $version in *[!0-9A-Za-z.+-]*) echo "bad version: $version" >&2; exit 2 ;; esac

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
pkg="$stage/imagenext"
mkdir -p "$pkg"
cp "$here/imagenext/config.php" "$here/imagenext/.htaccess" "$pkg/"
sed "s/^const INX_VERSION = '[^']*';/const INX_VERSION = '$version';/" "$here/imagenext/imagenext.php" > "$pkg/imagenext.php"
grep -q "^const INX_VERSION = '$version';" "$pkg/imagenext.php" || { echo "could not set the version" >&2; exit 1; }
cp "$here/README.txt" "$stage/README.txt"
cp "$repo/LICENSE" "$stage/LICENSE"

# platform, path, what file(1) must say
add_bin() {
  plat=$1; src=$2; want=$3
  if [ -z "$src" ]; then
    [ "$allow_missing" = 1 ] || { echo "--$plat is required (or --allow-missing)" >&2; exit 2; }
    echo "  $plat: (missing)"
    return
  fi
  [ -f "$src" ] || { echo "$plat: $src does not exist" >&2; exit 2; }
  desc=$(file -b "$src")
  echo "$desc" | grep -Eq "$want" || { echo "$plat: $src is not $want: $desc" >&2; exit 1; }
  case $plat in linux-*) echo "$desc" | grep -Eq 'static(-pie)? ?(linked|-pie linked)|statically linked' || { echo "$plat: not statically linked: $desc" >&2; exit 1; } ;; esac
  mkdir -p "$pkg/bin/$plat"
  cp "$src" "$pkg/bin/$plat/imagenext-batch"
  chmod 0755 "$pkg/bin/$plat/imagenext-batch"
  echo "  $plat: $desc"
}
echo "imagenext-php $version"
add_bin linux-amd64 "$linux_amd64" 'ELF 64-bit.*x86-64'
add_bin linux-arm64 "$linux_arm64" 'ELF 64-bit.*(ARM aarch64|aarch64)'
add_bin freebsd-amd64 "$freebsd_amd64" 'ELF 64-bit.*x86-64.*FreeBSD'

chmod 0644 "$pkg/imagenext.php" "$pkg/config.php" "$pkg/.htaccess" "$stage/README.txt" "$stage/LICENSE"
mkdir -p "$out"
zip="$out/imagenext-php_$version.zip"
rm -f "$zip"
# -X: no extra attributes (uid/gid, macOS); unix modes are kept, so the binaries stay 0755 where unzip honours them.
(cd "$stage" && TZ=UTC zip -X -q -r "$zip" README.txt LICENSE imagenext)
(cd "$out" && shasum -a 256 "imagenext-php_$version.zip" > "imagenext-php_$version.zip.sha256")
echo "wrote $zip"
unzip -l "$zip"
