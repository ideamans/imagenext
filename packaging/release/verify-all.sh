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
# The Apache packages pull in only apache2-bin / httpd-core: install the server first, as the manual does. apachectl on
# RHEL 9 and later is a systemd wrapper without -M, so ask the server binary. No grep -q: it closes the pipe early
# and pipefail turns that into a failure.
deb_apache='apache2ctl -M 2>/dev/null | grep imagenext_module >/dev/null && apache2ctl -t'
rpm_apache='httpd -M 2>/dev/null | grep imagenext_module >/dev/null && httpd -t'
nginx_check='nginx -T 2>/dev/null | grep imagenext >/dev/null && nginx -t'
ssh "$AMD64_HOST" "ONLY='bookworm trixie jammy noble' PRE='apt-get install -y -qq apache2 >/dev/null' CHECK='$deb_apache' bash -s -- libapache2-mod-imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='el8 el9 el10 al2023' PRE='dnf install -y -q httpd >/dev/null' CHECK='$rpm_apache' bash -s -- mod_imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='bookworm trixie jammy noble' CHECK='$nginx_check' bash -s -- libnginx-mod-http-imagenext" < "$v" || fail=$((fail + $?))
ssh "$AMD64_HOST" "ONLY='el8 el9 el10 al2023' CHECK='$nginx_check' bash -s -- nginx-module-imagenext" < "$v" || fail=$((fail + $?))
[ $fail = 0 ] || die "$fail distribution runs failed (logs in /tmp/verify-*.log on $AMD64_HOST)"
log "every package installs and loads on every distribution"
