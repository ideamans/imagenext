#!/usr/bin/env bash
# After release-all.sh: tag the released revision v<version>, push the tag and create the GitHub release with the
# CHANGELOG section of that version as its notes.
#   tag.sh <version> [rev]
set -euo pipefail
. "$(dirname "$0")/common.sh"
v=${1:?usage: tag.sh <version> [rev]}
rev=$(rev_id "${2:-HEAD}")
"$RELEASE_DIR/check-version.sh" "$v" "$rev"
notes=$(git -C "$REPO_DIR" show "$rev:CHANGELOG.md" |
  awk -v v="$v" '$0 ~ "^## [0-9-]+: " v "$" {on=1; next} /^## / {if (on) exit} on')
[ -n "$(printf '%s' "$notes" | tr -d '[:space:]')" ] || die "CHANGELOG.md has no notes under '## <date>: $v'"
git -C "$REPO_DIR" tag -a "v$v" -m "image/next $v" "$rev"
git -C "$REPO_DIR" push origin "v$v"
printf '%s\n' "$notes" | gh release create "v$v" -R ideamans/imagenext --title "image/next $v" --verify-tag --notes-file -
log "tagged v$v ($(short "$rev")) and created the GitHub release"
