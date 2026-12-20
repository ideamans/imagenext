#!/usr/bin/env bash
# Index and sign the FreeBSD pkg repositories of a generated site, on a FreeBSD host (pkg repo exists only there).
#   ./freebsd-sign.sh [output-dir] [ssh-host]
# Defaults: ~/.cache/imagenext-pkgsite/out and $PKGSITE_FREEBSD_HOST or $FREEBSD_HOST.
#
# Signing: pkg's own "pubkey" format, an RSA key separate from the OpenPGP key of apt / dnf
# ($PKGSITE_KEYS/freebsd-pkg.key; public half published as /freebsd/imagenext.pub by generate.sh).
# The private key goes to the host through ssh's stdin into a mode-600 file in a temporary directory, which is
# removed when the script ends. Run after build.sh and before deploy.sh.
set -euo pipefail
out=${1:-$HOME/.cache/imagenext-pkgsite/out}
host=${2:-${PKGSITE_FREEBSD_HOST:-${FREEBSD_HOST:-}}}
[ -n "$host" ] || { echo "${0##*/}: give the FreeBSD host (argument, PKGSITE_FREEBSD_HOST or FREEBSD_HOST)" >&2; exit 1; }
keys=${PKGSITE_KEYS:-$HOME/.local/share/imagenext-pkg}
[ -f "$keys/freebsd-pkg.key" ] || { echo "freebsd-sign.sh: missing $keys/freebsd-pkg.key" >&2; exit 1; }
[ -d "$out/freebsd" ] || { echo "freebsd-sign.sh: $out/freebsd not found (run build.sh)" >&2; exit 1; }

ssh_() { ssh -o BatchMode=yes "$host" "$@"; }
export COPYFILE_DISABLE=1  # macOS tar: no ._ AppleDouble files
remote=$(ssh_ 'mktemp -d /tmp/pkgsite.XXXXXX')
trap 'ssh_ "rm -rf $remote" || true' EXIT
ssh_ "umask 077; cat > $remote/key" < "$keys/freebsd-pkg.key"

abis=$(cd "$out/freebsd" && find . -mindepth 1 -maxdepth 1 -type d -name 'FreeBSD:*' -exec basename {} \; | sort)
[ -n "$abis" ] || { echo "freebsd-sign.sh: no FreeBSD:* directories" >&2; exit 1; }
# shellcheck disable=SC2086
tar -C "$out/freebsd" -cf - $abis | ssh_ "mkdir $remote/repo && tar -xf - -C $remote/repo"
signed=""
for abi in $abis; do
  # pkg repo refuses a directory without packages ("No package files have been found"); such an ABI stays
  # unindexed, and pkg update fails there until a package is built for it.
  if [ -z "$(find "$out/freebsd/$abi" -name '*.pkg' -print -quit)" ]; then
    echo "freebsd-sign.sh: $abi: no packages, not indexed"; continue
  fi
  echo "freebsd-sign.sh: $abi"
  signed="$signed $abi"
  ssh_ "cd $remote/repo/'$abi' && rm -f meta meta.conf packagesite.* data.* digests.* filesite.* && mkdir -p All && pkg repo -q . $remote/key"
done
# shellcheck disable=SC2086
[ -n "$signed" ] || exit 0
# shellcheck disable=SC2086
ssh_ "cd $remote/repo && tar -cf - $(printf "'%s' " $signed)" | tar -xf - -C "$out/freebsd"
ls -l "$out"/freebsd/*/meta.conf
