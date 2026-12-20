#!/usr/bin/env bash
# Generate, sign and deploy pkg.imagenext.net from the input tree ($PKGSITE_IN): build.sh, freebsd-sign.sh,
# deploy.sh of packaging/pkgsite. NO_DEPLOY=1 stops before the rsync (to look at $PKGSITE_OUT first).
#   publish.sh
set -euo pipefail
. "$(dirname "$0")/common.sh"
site="$PACKAGING_DIR/pkgsite"
"$site/build.sh" "$PKGSITE_IN" "$PKGSITE_OUT"
"$site/freebsd-sign.sh" "$PKGSITE_OUT" "$FREEBSD_HOST"
[ "${NO_DEPLOY:-0}" = 1 ] && { log "built and signed $PKGSITE_OUT (not deployed)"; exit 0; }
"$site/deploy.sh" "$PKGSITE_OUT"
