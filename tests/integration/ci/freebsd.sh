#!/bin/sh
# Integration tests on FreeBSD (as root, from the repository): builds the programs natively, the Apache module
# against the ports' apache24 and the nginx module against the pkg nginx, then runs every form.
#
#   tests/integration/ci/freebsd.sh [<results dir>]       (default target/it-results)
#
# Environment: FORMS, RECORDS, SCENARIO (passed to run.py), NGINX_MODULE=0 to skip the nginx module.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
results=${1:-$repo/target/it-results}
mkdir -p "$results"
log() { printf '\n== %s (%ss)\n' "$*" "$(($(date +%s) - T0))" >&2; }
T0=$(date +%s)

log "packages (FreeBSD $(freebsd-version), $(uname -m))"
export ASSUME_ALWAYS_YES=yes
# A slow mirror once held this step for 55 minutes (the job timed out): give each try 15 minutes, three tries.
export FETCH_TIMEOUT=60 FETCH_RETRY=3
for try in 1 2 3; do
    if timeout 900 pkg install -q rust cmake nasm ninja gmake pkgconf apache24 nginx python311 llvm pcre2 >/dev/null; then
        break
    fi
    [ $try = 3 ] && { echo "pkg install failed three times" >&2; exit 1; }
    log "pkg install: try $try failed or took over 15 minutes, again"
done

cd "$repo"
export GITHUB_STEP_SUMMARY=$results/summary.md
# targets outside the repository, which the VM copies back to the runner
export CARGO_TARGET_DIR=/root/inx-target
log "programs"
cargo build --release --locked -p imagenext-batch -p imagenext-watch -p imagenext-server -p imagenext-convert
# the forms run as www, which cannot enter /root
install -d /usr/local/inx-it/bin
for b in imagenext-batch imagenext-watch imagenext-server imagenext-convert; do
    install -m 0755 $CARGO_TARGET_DIR/release/$b /usr/local/inx-it/bin/$b
done
for k in apache nginx; do
    install -d /usr/local/libexec/imagenext/$k
    install -m 0755 $CARGO_TARGET_DIR/release/imagenext-convert /usr/local/libexec/imagenext/$k/imagenext-convert
done

log "Apache module ($(httpd -v | head -1))"
CARGO_TARGET_DIR=/root/inx-target-apache modules/apache/build.sh > "$results/apache-build.log" 2>&1 \
    || { tail -40 "$results/apache-build.log"; exit 1; }
args="--apache-module $repo/modules/apache/mod_imagenext.so"

if [ "${NGINX_MODULE:-1}" = 1 ]; then
    log "nginx module ($(nginx -v 2>&1))"
    if modules/nginx/build-freebsd.sh /root/inx-nginx-module > "$results/nginx-build.log" 2>&1; then
        args="$args --nginx-module /root/inx-nginx-module/ngx_http_imagenext_module.so"
    else
        tail -40 "$results/nginx-build.log"
        echo "the nginx module did not build: its scenarios are not run" >&2
        exit 1
    fi
fi

log "integration scenarios"
set +e
# shellcheck disable=SC2086
python3.11 tests/integration/run.py --bins /usr/local/inx-it/bin $args --forms "${FORMS:-auto}" \
    --records "${RECORDS:-auto,off,broken}" --scenario "${SCENARIO:-*}" --work /tmp/inx-it \
    --json "$results/results-freebsd.json"
rc=$?
log "done (exit $rc)"
[ $rc -eq 0 ] || tar -C /tmp -czf "$results/it-work-freebsd.tar.gz" inx-it 2>/dev/null
exit $rc
