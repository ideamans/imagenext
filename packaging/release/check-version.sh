#!/usr/bin/env bash
# Check that every package of a revision is at <version>: what each prints (`version`, the modules' start-up line,
# PHP's INX_VERSION) comes from these files. Also the CHANGELOG heading of the release.
#   check-version.sh <version> [rev | WORKTREE]   (default HEAD; WORKTREE reads the files on disk)
set -euo pipefail
. "$(dirname "$0")/common.sh"
v=${1:?usage: check-version.sh <version> [rev | WORKTREE]}
rev=${2:-HEAD}
cd "$REPO_DIR"
show() { if [ "$rev" = WORKTREE ]; then cat "$1"; else git show "$rev:$1"; fi; }
files() { if [ "$rev" = WORKTREE ]; then ls crates/*/Cargo.toml; else git ls-tree --name-only -r "$rev" crates | grep '/Cargo.toml$'; fi; }
bad=0
for f in $(files) modules/nginx/Cargo.toml; do
  got=$(show "$f" | awk -F'"' '/^version *=/{print $2; exit}')
  [ "$got" = "$v" ] || { echo "$f: version $got" >&2; bad=1; }
  while read -r dep; do
    [ -z "$dep" ] || { echo "$f: depends on $dep" >&2; bad=1; }
  done < <(show "$f" | grep -E '^imagenext-[a-z]+ = \{ version = ' | grep -v "version = \"$v\"" || true)
done
php=$(show php/imagenext/imagenext.php | sed -n "s/^const INX_VERSION = '\([^']*\)';/\1/p")
[ "$php" = "$v-dev" ] || { echo "php/imagenext/imagenext.php: INX_VERSION $php (want $v-dev)" >&2; bad=1; }
if [ "${NO_CHANGELOG:-}" != 1 ]; then
  show CHANGELOG.md | grep -qE "^## [0-9]{4}-[0-9]{2}-[0-9]{2}: $(printf '%s' "$v" | sed 's/\./\\./g')\$" ||
    { echo "CHANGELOG.md: no heading '## <date>: $v'" >&2; bad=1; }
fi
[ $bad = 0 ] || die "not every package is $v at $rev"
log "every package is $v at $rev"
