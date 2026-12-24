#!/usr/bin/env bash
# verify.sh for every package of a release, on the amd64 build host: the three programs on every distribution,
# then each module with its web server (deb and rpm names differ, so one run per family).
#   verify-all.sh
set -euo pipefail
. "$(dirname "$0")/common.sh"
[ -n "$AMD64_HOST" ] || die "set AMD64_HOST"
v="$RELEASE_DIR/verify.sh"
fail=0
ssh "$AMD64_HOST" 'bash -s -- imagenext-batch imagenext-watch imagenext-server' < "$v" || fail=$((fail + $?))
apache_check='apachectl -M 2>/dev/null | grep -q imagenext_module && apachectl -t'
nginx_check='nginx -T 2>/dev/null | grep -q imagenext && nginx -t'
ssh "$AMD64_HOST" "ONLY='bookworm trixie jammy noble' CHECK='$apache_check' bash -s -- libapache2-mod-imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='el8 el9 el10 al2023' CHECK='$apache_check' bash -s -- mod_imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='bookworm trixie jammy noble' CHECK='$nginx_check' bash -s -- libnginx-mod-http-imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='el8 el9 el10 al2023' CHECK='$nginx_check' bash -s -- nginx-module-imagenext" < "$v" || fail=$((fail + $?))
[ $fail = 0 ] || die "$fail distribution runs failed (logs in /tmp/verify-*.log on $AMD64_HOST)"
log "every package installs and loads on every distribution"
