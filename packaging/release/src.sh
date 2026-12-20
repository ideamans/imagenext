#!/usr/bin/env bash
# Make the source tarball of a revision, submodules (the bundled encoders) included. Every build starts from it,
# so uncommitted changes in the working tree never reach a release.
#   src.sh [rev]          prints the path: $REL_WORK/src/imagenext-<commit12>.tar.gz
set -euo pipefail
. "$(dirname "$0")/common.sh"
rev=$(rev_id "${1:-HEAD}")
s=$(short "$rev")
out="$REL_WORK/src/imagenext-$s.tar.gz"
if [ ! -s "$out" ]; then
  mkdir -p "$REL_WORK/src"
  tmp=$(mktemp -d "$REL_WORK/src/.tmp.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  mkdir "$tmp/imagenext"
  git -C "$REPO_DIR" archive "$rev" | tar -xf - -C "$tmp/imagenext"
  # submodules at the commits the revision records
  git -C "$REPO_DIR" ls-tree -r "$rev" | awk '$2 == "commit" {print $3, $4}' | while read -r sha path; do
    [ -e "$REPO_DIR/$path/.git" ] || die "submodule $path is not checked out (git submodule update --init)"
    mkdir -p "$tmp/imagenext/$path"
    git -C "$REPO_DIR/$path" archive "$sha" | tar -xf - -C "$tmp/imagenext/$path"
  done
  echo "$rev" > "$tmp/imagenext/.release-commit"
  tar --no-xattrs --no-mac-metadata --format=ustar -czf "$tmp/out.tar.gz" -C "$tmp" imagenext
  mv "$tmp/out.tar.gz" "$out"
fi
echo "$out"
