#!/usr/bin/env bash
# Assemble the PHP zip with php/build.sh of the revision and the three static imagenext-batch binaries built for it
# (build-bins.sh linux_amd64|linux_arm64|freebsd_amd64 <rev> imagenext-batch), and put it into the input tree:
# $PKGSITE_IN/imagenext-php/<version>/archives/imagenext-php_<version>.zip (served from download/imagenext-php/).
#   package-php.sh <version> [rev]
set -euo pipefail
. "$(dirname "$0")/common.sh"
ver=${1:?usage: package-php.sh <version> [rev]}
rev=$(rev_id "${2:-HEAD}")
s=$(short "$rev")
b="$REL_WORK/bin/$s"
for p in linux_amd64 linux_arm64 freebsd_amd64; do
  [ -s "$b/$p/imagenext-batch" ] || die "no imagenext-batch for $p at $s (build-bins.sh $p $s imagenext-batch)"
done
src=$("$RELEASE_DIR/src.sh" "$rev")
w="$REL_WORK/stage/php-$ver"
rm -rf "$w"; mkdir -p "$w"
tar -xzf "$src" -C "$w"
sh "$w/imagenext/php/build.sh" --version "$ver" --out "$w/dist" \
  --linux-amd64 "$b/linux_amd64/imagenext-batch" --linux-arm64 "$b/linux_arm64/imagenext-batch" \
  --freebsd-amd64 "$b/freebsd_amd64/imagenext-batch"
d="$PKGSITE_IN/imagenext-php/$ver"
rm -rf "$d"; mkdir -p "$d/archives"
echo "image/next for PHP: a zip to upload to a site on shared hosting; serves WebP and AVIF versions of its images" \
  > "$PKGSITE_IN/imagenext-php/description"
cp "$w/dist/imagenext-php_$ver.zip" "$d/archives/"
(cd "$d/archives" && shasum -a 256 -- * > ../SHA256SUMS)
(cd "$d" && find . -type f | sort)
