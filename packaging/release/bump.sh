#!/usr/bin/env bash
# Set the version of every package (they are released together, with one version): the workspace crates, their
# dependencies on each other, the nginx module, PHP's INX_VERSION (<version>-dev in the tree; php/build.sh stamps the
# release), and the lock files. Then check-version.sh. Commit the result yourself.
#   bump.sh <version>
set -euo pipefail
. "$(dirname "$0")/common.sh"
v=${1:?usage: bump.sh <version>}
[[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "not MAJOR.MINOR.PATCH: $v"
cd "$REPO_DIR"
for f in crates/*/Cargo.toml modules/nginx/Cargo.toml; do
  # The package's own version (the first `version =`), and `imagenext-* = { version = "…", path = … }` dependencies.
  V=$v perl -0777 -pi -e 's/^version = "[^"]*"/version = "$ENV{V}"/m; s/^(imagenext-[a-z]+ = \{ version = )"[^"]*"/$1"$ENV{V}"/mg' "$f"
done
V=$v perl -pi -e "s/^const INX_VERSION = '[^']*';/const INX_VERSION = '\$ENV{V}-dev';/" php/imagenext/imagenext.php
cargo update -q -w
cargo update -q -w --manifest-path modules/nginx/Cargo.toml
cargo update -q -w --manifest-path modules/nginx/tests-logic/Cargo.toml
NO_CHANGELOG=1 "$RELEASE_DIR/check-version.sh" "$v" WORKTREE
log "every package is $v (not committed)"
