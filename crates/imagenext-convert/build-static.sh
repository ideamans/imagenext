#!/bin/sh
# Builds the static imagenext-convert the Apache and nginx module packages bundle.
# Run it in the musl builder (imagenext-build/static-musl: Alpine, where the default
# target is *-unknown-linux-musl with crt-static), from anywhere:
#
#   docker run --rm -v "$PWD":/src imagenext-build/static-musl crates/imagenext-convert/build-static.sh
#
# Output: $CARGO_TARGET_DIR/release/imagenext-convert (default /tmp/imagenext-convert-target).
#
# MDB_USE_SYSV_SEM: the records (LMDB) are opened at the same time by the web server's
# processes (glibc, the module) and this program (musl). LMDB's default lock on Linux
# is a pthread mutex inside lock.mdb, whose layout differs between the two C
# libraries (MDB_VERSION_MISMATCH). System V semaphores work across them. The module
# (modules/apache/build.sh) is built the same way; so must be every image/next binary
# that may share a site's records.
set -eu
repo=$(cd "$(dirname "$0")/../.." && pwd)
: "${CARGO_TARGET_DIR:=/tmp/imagenext-convert-target}"
export CARGO_TARGET_DIR
CFLAGS="${CFLAGS:-} -DMDB_USE_SYSV_SEM"
export CFLAGS
cd "$repo"
cargo build --release -p imagenext-convert
bin="$CARGO_TARGET_DIR/release/imagenext-convert"
strip "$bin" 2>/dev/null || true
file "$bin" 2>/dev/null || true
ls -l "$bin"
