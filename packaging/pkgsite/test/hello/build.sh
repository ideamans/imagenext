#!/usr/bin/env bash
# Build the test package imagenext-hello 0.0.1 into an input tree for generate (see ../../README.md).
# The input dir must be visible to docker (with colima: under $HOME).
#   test/hello/build.sh <input-dir>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
in=${1:?usage: build.sh <input-dir>}
mkdir -p "$in"; in=$(cd "$in" && pwd)
v=0.0.1
d="$in/imagenext-hello/$v"
rm -rf "$in/imagenext-hello"
mkdir -p "$d"/{archives,deb/trixie,deb/noble,rpm/9,rpm/10}
echo "Test package for the pkg.imagenext.net pipeline. Not part of image/next." > "$in/imagenext-hello/description"

work=$(mktemp -d "$in/.build.XXXXXX")  # under the input dir: colima shares only $HOME
trap 'rm -rf "$work"' EXIT
docker run --rm -v "$here:/src:ro" -v "$work:/out" -w /src goreleaser/nfpm:v2.41.1 pkg --packager deb --target /out/ >/dev/null
docker run --rm -v "$here:/src:ro" -v "$work:/out" -w /src goreleaser/nfpm:v2.41.1 pkg --packager rpm --target /out/ >/dev/null
# amd64 only (the shell script would run anywhere; the real programs are per architecture), placed per suite / release as the real modules would be
for s in trixie noble; do cp "$work"/*.deb "$d/deb/$s/"; done
for r in 9 10; do cp "$work"/*.rpm "$d/rpm/$r/"; done

# archives, named as the real ones: <pkg>_<ver>_<os>_<arch>.tar.gz / _windows_amd64.zip
mkdir -p "$work/a"
cp "$here/imagenext-hello" "$work/a/"
printf 'imagenext-hello %s: test package for pkg.imagenext.net\n' "$v" > "$work/a/README.txt"
for t in linux_amd64 linux_arm64 freebsd_amd64 darwin_arm64; do
  tar --format=ustar -czf "$d/archives/imagenext-hello_${v}_${t}.tar.gz" -C "$work/a" imagenext-hello README.txt
done
( cd "$work/a" && printf '@echo hello from imagenext-hello %s\r\n' "$v" > imagenext-hello.cmd &&
  rm -f "$d/archives/imagenext-hello_${v}_windows_amd64.zip" && zip -q "$d/archives/imagenext-hello_${v}_windows_amd64.zip" imagenext-hello.cmd README.txt )
( cd "$d/archives" && shasum -a 256 * > ../SHA256SUMS )
find "$d" -type f | sort
