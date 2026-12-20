#!/bin/sh
# Builds ngx_http_imagenext_module.so on FreeBSD for the nginx of the pkg repository this host uses
# (quarterly by default), the FreeBSD counterpart of build-in-container.sh. Run it as root on the
# oldest supported FreeBSD release of the major version, from anywhere:
#
#   modules/nginx/build-freebsd.sh [<output dir>]     (default: target/nginx-modules/freebsd)
#
# 1. installs the pkg nginx (for its version and `nginx -V`), llvm (libclang for bindgen) and gmake;
# 2. downloads that version's source from nginx.org;
# 3. configures it with the package's arguments (minus its dynamic modules) plus --with-compat and
#    --add-dynamic-module=modules/nginx, then `gmake modules`;
# 4. writes the .so and BUILDINFO (nginx -V, the version it must be loaded into) to the output.
#
# FreeBSD has one C library, so LMDB keeps its default lock (POSIX mutexes); the converter built
# natively on FreeBSD (build-bins.sh freebsd_amd64) shares it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out=${1:-$repo/target/nginx-modules/freebsd}
mkdir -p "$out"; out=$(cd "$out" && pwd)
log() { printf '== %s\n' "$*" >&2; }

export ASSUME_ALWAYS_YES=yes
pkg info -e nginx || pkg install -q nginx >/dev/null
pkg info -e gmake || pkg install -q gmake >/dev/null
pkg info -e pcre2 || pkg install -q pcre2 >/dev/null
if ! ls /usr/local/llvm*/lib/libclang.so >/dev/null 2>&1; then pkg install -q llvm >/dev/null; fi
LIBCLANG_PATH=$(dirname "$(ls /usr/local/llvm*/lib/libclang.so | sort -V | tail -n1)")
export LIBCLANG_PATH
command -v cargo >/dev/null || pkg install -q rust >/dev/null

version=${NGINX_VERSION:-$(nginx -v 2>&1 | sed -n 's|.*nginx/\([0-9.]*\).*|\1|p')}
log "nginx $version (FreeBSD $(freebsd-version), $(uname -m))"

w=$(mktemp -d /tmp/inx-nginx-build.XXXXXX)
trap 'rm -rf "$w"' EXIT
cd "$w"
fetch -q -o nginx.tar.gz "https://nginx.org/download/nginx-$version.tar.gz"
tar xzf nginx.tar.gz
src=$w/nginx-$version

# The module and imagenext-core, with a root manifest holding only what the core inherits.
mkdir -p "$w/repo/modules" "$w/repo/crates"
cp -a "$repo/modules/nginx" "$w/repo/modules/nginx"
cp -a "$repo/crates/imagenext-core" "$w/repo/crates/imagenext-core"
{
    printf '[workspace]\nresolver = "2"\nmembers = ["crates/imagenext-core"]\nexclude = ["modules/nginx"]\n\n'
    sed -n '/^\[workspace.package\]/,$p' "$repo/Cargo.toml"
} > "$w/repo/Cargo.toml"

args=$(nginx -V 2>&1 | sed -n 's/^configure arguments: //p')
eval "set -- $args"
keep=
for a in "$@"; do
    case $a in
        --with-*=dynamic|--add-dynamic-module=*|--add-module=*|--with-cc-opt=*|--with-ld-opt=*) ;;
        --with-compat|--with-debug|--with-threads|--with-file-aio) keep="$keep '$a'" ;;
        --with-http_*|--with-pcre*|--with-stream*|--with-mail*|--with-poll_module|--with-select_module) keep="$keep '$a'" ;;
        --prefix=*|--sbin-path=*|--modules-path=*|--conf-path=*|--error-log-path=*|--http-log-path=*|--pid-path=*|--lock-path=*|--http-*-temp-path=*|--user=*|--group=*) keep="$keep '$a'" ;;
        *) ;;
    esac
done
case " $args " in *" --with-compat "*) ;; *) log "warning: nginx $version is not built --with-compat" ;; esac
cd "$src"
log "./configure $keep --with-compat --add-dynamic-module=modules/nginx"
eval "./configure $keep --with-compat --with-cc-opt='-O2 -g -I/usr/local/include' --with-ld-opt='-L/usr/local/lib' \
    --add-dynamic-module=$w/repo/modules/nginx" > "$w/configure.log" 2>&1 || { tail -30 "$w/configure.log"; exit 1; }
log "gmake modules"
gmake -j"$(sysctl -n hw.ncpu)" modules > "$w/make.log" 2>&1 || { tail -60 "$w/make.log"; exit 1; }

cp objs/ngx_http_imagenext_module.so "$out/"
strip --strip-debug "$out/ngx_http_imagenext_module.so"
{
    echo "target: freebsd"
    echo "arch: $(uname -m)"
    echo "nginx: $version"
    echo "configure: $keep --with-compat"
    echo "package nginx -V:"
    nginx -V 2>&1 | sed 's/^/  /'
} > "$out/BUILDINFO"
log "done: $out/ngx_http_imagenext_module.so ($(du -h "$out/ngx_http_imagenext_module.so" | cut -f1))"
