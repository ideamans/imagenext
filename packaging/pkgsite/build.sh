#!/usr/bin/env bash
# Generate the site from an input tree, in the pkgsite container.
#   ./build.sh [input-dir] [output-dir]
# Defaults: ~/.cache/imagenext-pkgsite/in and ~/.cache/imagenext-pkgsite/out. Both must be visible to docker
# (with colima: under $HOME). Keys come from $PKGSITE_KEYS (default ~/.local/share/imagenext-pkg).
# Other settings pass through as environment variables: SUITES, EL_RELEASES, EL_ALIASES, FREEBSD_ABIS, SITE_URL,
# PROTOTYPE, SOURCE_DATE_EPOCH (see generate.sh).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
in=${1:-$HOME/.cache/imagenext-pkgsite/in}
out=${2:-$HOME/.cache/imagenext-pkgsite/out}
keys=${PKGSITE_KEYS:-$HOME/.local/share/imagenext-pkg}
for f in signing-key.asc passphrase; do
  [ -f "$keys/$f" ] || { echo "build.sh: missing $keys/$f (see README.md, Signing keys)" >&2; exit 1; }
done
mkdir -p "$out"
in=$(cd "$in" && pwd); out=$(cd "$out" && pwd)
docker build -q -t imagenext-pkgsite "$here" > /dev/null
envs=()
for v in SUITES DEB_ARCHES EL_RELEASES RPM_ARCHES EL_ALIASES FREEBSD_ABIS SITE_URL PROTOTYPE SOURCE_DATE_EPOCH; do
  [ -n "${!v:-}" ] && envs+=(-e "$v=${!v}")
done
docker run --rm ${envs[@]+"${envs[@]}"} --user "$(id -u):$(id -g)" \
  -v "$in:/in:ro" -v "$out:/out" \
  -v "$keys/signing-key.asc:/keys/signing-key.asc:ro" -v "$keys/passphrase:/keys/passphrase:ro" \
  -v "$keys/freebsd-pkg.pub:/keys/freebsd-pkg.pub:ro" \
  imagenext-pkgsite
