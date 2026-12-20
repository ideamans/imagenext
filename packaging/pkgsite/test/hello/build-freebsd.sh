#!/usr/bin/env bash
# Build the FreeBSD pkg of imagenext-hello 0.0.1 on a FreeBSD host and add it to the input tree.
#   test/hello/build-freebsd.sh <input-dir> [ssh-host]      (host default $PKGSITE_FREEBSD_HOST or $FREEBSD_HOST)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
in=${1:?usage: build-freebsd.sh <input-dir> [ssh-host]}
host=${2:-${PKGSITE_FREEBSD_HOST:-${FREEBSD_HOST:-}}}
[ -n "$host" ] || { echo "${0##*/}: give the FreeBSD host (argument, PKGSITE_FREEBSD_HOST or FREEBSD_HOST)" >&2; exit 1; }
v=0.0.1
ssh_() { ssh -o BatchMode=yes "$host" "$@"; }
abi=$(ssh_ 'pkg config abi')
remote=$(ssh_ 'mktemp -d /tmp/hello.XXXXXX')
trap 'ssh_ "rm -rf $remote" || true' EXIT
ssh_ "mkdir -p $remote/root/usr/local/bin $remote/out && cat > $remote/root/usr/local/bin/imagenext-hello && chmod 755 $remote/root/usr/local/bin/imagenext-hello" < "$here/imagenext-hello"
ssh_ "cat > $remote/manifest" <<EOF
name: imagenext-hello
version: "$v"
origin: test/imagenext-hello
comment: "Test package for the pkg.imagenext.net pipeline. Not part of image/next."
desc: "Test package for the pkg.imagenext.net pipeline (prints a greeting with jq). Not part of image/next."
maintainer: packages@imagenext.net
www: https://pkg.imagenext.net/
prefix: /usr/local
abi: "$abi"
deps: { jq: { origin: textproc/jq, version: "0" } }
files: { /usr/local/bin/imagenext-hello: "" }
EOF
ssh_ "pkg create -M $remote/manifest -r $remote/root -o $remote/out"
mkdir -p "$in/imagenext-hello/$v/freebsd/$abi"
ssh_ "cat $remote/out/imagenext-hello-$v.pkg" > "$in/imagenext-hello/$v/freebsd/$abi/imagenext-hello-$v.pkg"
ls -l "$in/imagenext-hello/$v/freebsd/$abi/"
