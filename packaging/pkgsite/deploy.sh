#!/usr/bin/env bash
# Publish the generated site to pkg.imagenext.net (web-g6) with rsync.
#   ./deploy.sh [output-dir]          default ~/.cache/imagenext-pkgsite/out
# PKGSITE_DEST overrides the target (default web-g6:/root/web/vhosts/pkg.imagenext.net/html/).
#
# Two passes so that a client never sees an index naming a file that is not there yet: first the packages and
# archives (nothing deleted), then the indexes, signatures and pages, deleting what the new site no longer has.
set -euo pipefail
out=${1:-$HOME/.cache/imagenext-pkgsite/out}
dest=${PKGSITE_DEST:-web-g6:/root/web/vhosts/pkg.imagenext.net/html/}
[ -f "$out/index.html" ] && [ -f "$out/imagenext.asc" ] || { echo "deploy.sh: $out is not a generated site" >&2; exit 1; }

for d in "$out"/freebsd/FreeBSD:*/; do
  [ -d "$d" ] || continue
  if [ ! -f "$d/meta.conf" ]; then
    echo "deploy.sh: warning: $(basename "$d") is not indexed and signed (run freebsd-sign.sh first); pkg update will fail there" >&2
  fi
done

chmod -R u=rwX,go=rX "$out"
# -H keeps the hard links between suites; works with macOS's openrsync and GNU rsync alike
common=(-rlptH)
# pass 1: payload only
rsync "${common[@]}" \
  --include='*/' \
  --include='*.deb' --include='*.rpm' --include='*.pkg' --include='*.tar.gz' --include='*.zip' \
  --exclude='*' \
  "$out/" "$dest"
# pass 2: everything, then delete what is gone
rsync "${common[@]}" --delete-after "$out/" "$dest"
echo "deploy.sh: published $out to $dest"
