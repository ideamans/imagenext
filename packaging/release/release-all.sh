#!/usr/bin/env bash
# Release every package of a revision at one version (image/next releases all six together): check the versions,
# build the programs on every platform, the SELinux policy and every module, package all of them, publish
# pkg.imagenext.net and install the packages on clean containers. Tagging is a separate step (tag.sh), after
# looking at the result.
#   release-all.sh [--rev <rev>] [--no-publish] [--no-verify] <version>
# A platform or module target that fails to build stops the release (nothing is published): rerun the one that
# failed (build-bins.sh / build-modules.sh), then this script again with the same revision (finished builds are kept
# per commit in $REL_WORK). Advisories for fixes go into $PKGSITE_IN/.advisories/ before this runs (README.md).
set -euo pipefail
. "$(dirname "$0")/common.sh"
rev=HEAD; publish=yes; verify=yes
while [ $# -gt 0 ]; do
  case "$1" in
  --rev) rev=$2; shift 2 ;;
  --no-publish) publish=no; verify=no; shift ;;
  --no-verify) verify=no; shift ;;
  -*) die "unknown option $1" ;;
  *) break ;;
  esac
done
v=${1:?usage: release-all.sh [--rev <rev>] [--no-publish] [--no-verify] <version>}
rev=$(rev_id "$rev")
"$RELEASE_DIR/check-version.sh" "$v" "$rev"
[ -n "$AMD64_HOST" ] && [ -n "$FREEBSD_HOST" ] && [ -n "$WINDOWS_HOST" ] || die "set AMD64_HOST, FREEBSD_HOST, WINDOWS_HOST (common.sh)"
"$RELEASE_DIR/src.sh" "$rev" > /dev/null
logs="$REL_WORK/logs/$(short "$rev")"; mkdir -p "$logs"
log "logs in $logs"

pids=()
start() { local name=$1; shift; "$@" > "$logs/$name.log" 2>&1 & pids+=("$name:$!"); }
for p in linux_amd64 linux_arm64 freebsd_amd64; do
  start "bins-$p" "$RELEASE_DIR/build-bins.sh" "$p" "$rev" imagenext-batch imagenext-watch imagenext-server imagenext-convert
done
for p in windows_amd64 darwin_arm64; do
  start "bins-$p" "$RELEASE_DIR/build-bins.sh" "$p" "$rev" imagenext-batch imagenext-watch imagenext-server
done
start selinux "$RELEASE_DIR/build-selinux.sh" "$rev"
# shellcheck disable=SC2086
start modules "$RELEASE_DIR/build-modules.sh" "$rev" $ALL_MODULE_TARGETS
failed=()
for pp in "${pids[@]}"; do
  if wait "${pp#*:}"; then log "${pp%%:*}: ok"; else log "${pp%%:*}: FAILED ($logs/${pp%%:*}.log)"; failed+=("${pp%%:*}"); fi
done
[ ${#failed[@]} = 0 ] || die "failed: ${failed[*]}; nothing was packaged"

for p in imagenext-batch imagenext-watch imagenext-server; do "$RELEASE_DIR/package.sh" "$p" "$v" "$rev"; done
"$RELEASE_DIR/package-module.sh" apache "$v" "$rev"
"$RELEASE_DIR/package-module.sh" nginx "$v" "$rev"
"$RELEASE_DIR/package-php.sh" "$v" "$rev"
[ "$publish" = yes ] || { log "packaged $v; not published (--no-publish)"; exit 0; }
"$RELEASE_DIR/publish.sh"
[ "$verify" = yes ] || { log "published $v; not verified (--no-verify)"; exit 0; }
"$RELEASE_DIR/verify-all.sh"
log "released $v ($(short "$rev")); next: tag.sh $v"
