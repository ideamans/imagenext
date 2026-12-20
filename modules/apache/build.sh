#!/bin/sh
# Builds mod_imagenext.so for this system's Apache (run it in the distribution's
# builder container, from anywhere): the imagenext-ffi static library with this
# system's toolchain, then the module with apxs.
#
#   modules/apache/build.sh                      # Linux: converter /usr/libexec/imagenext/apache/imagenext-convert
#   CONVERTER=/usr/local/libexec/imagenext/apache/imagenext-convert modules/apache/build.sh   # FreeBSD
#
# Output: modules/apache/mod_imagenext.so. CARGO_TARGET_DIR defaults to a directory
# outside the source tree, so builds for several distributions do not mix.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
: "${CARGO_TARGET_DIR:=/tmp/imagenext-apache-target}"
export CARGO_TARGET_DIR
case "$(uname -s)" in
  FreeBSD) : "${CONVERTER:=/usr/local/libexec/imagenext/apache/imagenext-convert}"; MAKE=${MAKE:-gmake} ;;
  *)       : "${CONVERTER:=/usr/libexec/imagenext/apache/imagenext-convert}"; MAKE=${MAKE:-make} ;;
esac
# LMDB (the records) must use the same shared lock in every process that opens it:
# Apache's children (glibc) read while the bundled converter (static musl) writes.
# Its default on Linux, a robust pthread mutex inside lock.mdb, differs between glibc
# and musl (MDB_VERSION_MISMATCH, records unusable). System V semaphores are kernel
# objects and work across both; every image/next binary must be built this way.
case "$(uname -s)" in
  Linux) CFLAGS="${CFLAGS:-} -DMDB_USE_SYSV_SEM"; export CFLAGS ;;
esac
cd "$repo"
cargo build --release -p imagenext-ffi
$MAKE -C "$here" clean >/dev/null
$MAKE -C "$here" FFI_LIB="$CARGO_TARGET_DIR/release/libimagenext_ffi.a" CONVERTER="$CONVERTER" ${APXS:+APXS="$APXS"}
ls -l "$here/mod_imagenext.so"
