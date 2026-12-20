#!/usr/bin/env bash
# Build and package programs for every platform, then publish (the whole flow for imagenext-batch, -watch, -server).
#   release.sh [--rev <rev>] [--platforms "<list>"] [--no-publish] <package>=<version>...
#   e.g. release.sh imagenext-batch=0.1.0 imagenext-watch=0.1.0
# Platforms default to $ALL_PLATFORMS; one that fails to build is reported and left out of the packages.
set -euo pipefail
. "$(dirname "$0")/common.sh"
rev=HEAD; platforms=$ALL_PLATFORMS; publish=yes
while [ $# -gt 0 ]; do
  case "$1" in
  --rev) rev=$2; shift 2 ;;
  --platforms) platforms=$2; shift 2 ;;
  --no-publish) publish=no; shift ;;
  -*) die "unknown option $1" ;;
  *) break ;;
  esac
done
[ $# -gt 0 ] || die "usage: release.sh [--rev <rev>] [--platforms <list>] [--no-publish] <package>=<version>..."
rev=$(rev_id "$rev")
crates=()
for pv in "$@"; do
  p=${pv%%=*}; v=${pv#*=}
  [ "$(crate_version "$rev" "$p")" = "$v" ] || die "$p is not $v at $(short "$rev")"
  crates+=("$p")
done
"$RELEASE_DIR/src.sh" "$rev" > /dev/null
logs="$REL_WORK/logs/$(short "$rev")"; mkdir -p "$logs"
pids=()
for p in $platforms; do
  "$RELEASE_DIR/build-bins.sh" "$p" "$rev" "${crates[@]}" > "$logs/$p.log" 2>&1 &
  pids+=("$p:$!")
done
for pp in "${pids[@]}"; do
  if wait "${pp#*:}"; then log "${pp%%:*}: ok"; else log "${pp%%:*}: FAILED (see $logs/${pp%%:*}.log)"; fi
done
for pv in "$@"; do "$RELEASE_DIR/package.sh" "${pv%%=*}" "${pv#*=}" "$rev"; done
[ "$publish" = yes ] && "$RELEASE_DIR/publish.sh"
