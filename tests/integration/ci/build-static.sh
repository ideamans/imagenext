#!/bin/sh
# Builds the static Linux programs (musl, LMDB on SysV semaphores, as the release does) for docker's default
# architecture: imagenext-batch, -watch, -server and -convert into <out dir>.
#
#   tests/integration/ci/build-static.sh [<out dir>]       (default target/it-bins)
#
# Uses rust:1-alpine with the packages of the release builder (prototype/builders/static-musl). Cargo's registry
# and target go to INX_STATIC_CACHE (default target/it-static), so a second build is incremental.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out=${1:-$repo/target/it-bins}
cache=${INX_STATIC_CACHE:-$repo/target/it-static}
mkdir -p "$out" "$cache/registry" "$cache/target"
out=$(cd "$out" && pwd)
cache=$(cd "$cache" && pwd)
docker run --rm -v "$repo:/src:ro" -v "$out:/out" -v "$cache/registry:/usr/local/cargo/registry" \
    -v "$cache/target:/target" -e CARGO_TARGET_DIR=/target -e CARGO_TERM_COLOR=never -e CMAKE_GENERATOR=Ninja \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" -w /src rust:1-alpine sh -c '
    set -e
    apk add --no-cache build-base cmake samurai nasm perl git make pkgconf linux-headers clang-dev llvm-dev >/dev/null
    cargo build --release --locked -p imagenext-batch -p imagenext-watch -p imagenext-server -p imagenext-convert
    for b in imagenext-batch imagenext-watch imagenext-server imagenext-convert; do
        install -m 0755 /target/release/$b /out/$b
    done
    chown -R "$HOST_UID:$HOST_GID" /out /target /usr/local/cargo/registry'
file "$out/imagenext-batch" 2>/dev/null || true
