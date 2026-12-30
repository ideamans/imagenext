#!/usr/bin/env bash
# Package the programs imagenext-batch, imagenext-watch and imagenext-server from built binaries, and put the result
# into the site generator's input tree ($PKGSITE_IN/<package>/<version>/, replaced as a whole).
#   package.sh <package> <version> [rev]
#
# Uses whatever build-bins.sh produced for the commit ($REL_WORK/bin/<commit12>/<platform>/); a platform without
# a binary is left out (and listed at the end). Produces:
#   deb (amd64, arm64; one for every suite: deb/any)     rpm (x86_64, aarch64; one for every EL release: rpm/any)
#   FreeBSD pkg (pkg create on $FREEBSD_HOST)            archives <pkg>_<ver>_<os>_<arch>.tar.gz / _windows_amd64.zip
#   SHA256SUMS of the archives
# Contents (docs/en/guide/install.md, "What the packages install"; reference/configuration.md "Per operating system"):
#   Linux    /usr/bin/<pkg>, /etc/imagenext/<form>.toml (conffile), /var/lib/imagenext (root 0755),
#            /usr/lib/systemd/system/<pkg>.service (watch, server; disabled; the rhel variant in the rpm)
#   FreeBSD  /usr/local/bin/<pkg>, /usr/local/etc/imagenext/<form>.toml.sample, /var/db/imagenext,
#            /usr/local/etc/rc.d/imagenext_<form> and /usr/local/etc/newsyslog.conf.d/<pkg>.conf (watch, server)
set -euo pipefail
. "$(dirname "$0")/common.sh"
pkg=${1:?usage: package.sh <package> <version> [rev]}
ver=${2:?usage: package.sh <package> <version> [rev]}
rev=$(rev_id "${3:-HEAD}")
s=$(short "$rev")
# Package release: bump it (RELEASE=2 ...) when the same version is published again with other contents.
rel=${RELEASE:-1}
if [ "$rel" -gt 1 ]; then fbver="${ver}_$((rel - 1))"; else fbver=$ver; fi   # FreeBSD: PORTREVISION
form=${pkg#imagenext-}
case "$form" in
batch) service=no; summary="image/next batch converter: converts a site's JPEG, PNG and GIF images to WebP and AVIF" ;;
watch) service=yes; summary="image/next watch: converts a site's images to WebP and AVIF as they change (service)" ;;
server) service=yes; summary="image/next web server: serves a site's images as WebP and AVIF (local or proxy mode)" ;;
*) die "package.sh handles imagenext-batch, -watch and -server (modules: package-module.sh)" ;;
esac
cv=$(crate_version "$rev" "$pkg")
[ "$cv" = "$ver" ] || die "$pkg is version $cv at $s, not $ver (crates/$pkg/Cargo.toml)"

files="$PACKAGING_DIR/files/$form"
bins="$REL_WORK/bin/$s"
stage="$REL_WORK/stage/$pkg-$ver"
rm -rf "$stage"; mkdir -p "$stage"/{deb,rpm,freebsd,archives,a}
git -C "$REPO_DIR" show "$rev:LICENSE" > "$stage/LICENSE"
# packaging files as of the revision, not the working tree
mkdir -p "$stage/files"
git -C "$REPO_DIR" archive "$rev" "packaging/files/$form" | tar -xf - -C "$stage/files" --strip-components 3
files="$stage/files"

have() { [ -s "$bins/$1/$(exe_name "$1" "$pkg")" ]; }
missing=()

# ---- deb and rpm (nfpm) ----------------------------------------------------------------------------------------
cat > "$stage/postinstall.sh" <<EOF
#!/bin/sh
# deb: configure [old-version]; rpm: \$1 = 1 (install) or 2+ (upgrade). The unit stays disabled.
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
  case "\$1:\${2:-}" in
    configure:?*|[2-9]:*) systemctl try-restart $pkg.service >/dev/null 2>&1 || : ;;
  esac
fi
exit 0
EOF
cat > "$stage/preremove.sh" <<EOF
#!/bin/sh
# deb: remove | upgrade ...; rpm: \$1 = 0 (erase) or 1 (upgrade). Stop and disable only when the package goes.
case "\$1" in
  remove|0)
    if [ -d /run/systemd/system ]; then systemctl disable --now $pkg.service >/dev/null 2>&1 || :; fi ;;
esac
exit 0
EOF
cat > "$stage/postremove.sh" <<'EOF'
#!/bin/sh
if [ -d /run/systemd/system ]; then systemctl daemon-reload >/dev/null 2>&1 || :; fi
exit 0
EOF

if [ "$form" = server ]; then
  selinux="$REL_WORK/selinux/$s/imagenext.cil"   # build-selinux.sh <rev>
  [ -s "$selinux" ] || die "no SELinux policy $selinux (build-selinux.sh $s)"
  cp "$selinux" "$stage/imagenext.cil"
  mkdir -p "$stage/selinux"
  git -C "$REPO_DIR" archive "$rev" packaging/files/selinux | tar -xf - -C "$stage/selinux" --strip-components 3
  { sed '$d' "$stage/postinstall.sh"; cat "$stage/selinux/rpm-post.sh"; echo 'exit 0'; } > "$stage/postinstall-selinux.sh"
  { sed '$d' "$stage/postremove.sh"; cat "$stage/selinux/rpm-postun.sh"; echo 'exit 0'; } > "$stage/postremove-selinux.sh"
fi

nfpm_yaml() { # <fmt> <arch: amd64|arm64> <binary path relative to stage>
  local fmt=$1 arch=$2 bin=$3 unit
  cat <<EOF
name: $pkg
arch: $arch
platform: linux
version: $ver
release: $rel
section: graphics
priority: optional
maintainer: $MAINTAINER
vendor: image/next
homepage: $HOMEPAGE
license: MIT
description: |-
  $summary.
  Static binary; no runtime dependencies. Configuration: /etc/imagenext/$form.toml.
  Manual: https://imagenext.net/en/$form/
contents:
  - src: $bin
    dst: /usr/bin/$pkg
    file_info: { mode: 0755 }
  - src: files/$form.toml
    dst: /etc/imagenext/$form.toml
    type: config|noreplace
    file_info: { mode: 0644 }
  - dst: /etc/imagenext
    type: dir
    file_info: { mode: 0755 }
  - dst: /var/lib/imagenext
    type: dir
    file_info: { mode: 0755 }
  - src: LICENSE
    dst: /usr/share/doc/$pkg/copyright
    file_info: { mode: 0644 }
EOF
  if [ "$service" = yes ]; then
    if [ "$fmt" = rpm ]; then unit="files/$pkg.rhel.service"; else unit="files/$pkg.service"; fi
    # The server's rpm also carries the SELinux policy (its port; build-selinux.sh, packaging/files/selinux/).
    local sx=""
    if [ "$fmt" = rpm ] && [ "$form" = server ]; then
      sx=-selinux
      cat <<EOF
  - src: imagenext.cil
    dst: /usr/share/selinux/packages/imagenext/$pkg/imagenext.cil
    file_info: { mode: 0644 }
EOF
    fi
    cat <<EOF
  - src: $unit
    dst: /usr/lib/systemd/system/$pkg.service
    file_info: { mode: 0644 }
scripts:
  postinstall: postinstall$sx.sh
  preremove: preremove.sh
  postremove: postremove$sx.sh
EOF
  fi
  cat <<EOF
rpm:
  group: Applications/Multimedia
  summary: "$summary"
EOF
}

for arch in amd64 arm64; do
  if ! have "linux_$arch"; then missing+=("linux_$arch"); continue; fi
  cp "$bins/linux_$arch/$pkg" "$stage/$pkg.linux_$arch"
  for fmt in deb rpm; do
    nfpm_yaml $fmt $arch "$pkg.linux_$arch" > "$stage/nfpm-$fmt-$arch.yaml"
    docker run --rm --user "$(id -u):$(id -g)" -v "$stage:/w" -w /w "$NFPM_IMAGE" \
      pkg --config "nfpm-$fmt-$arch.yaml" --packager $fmt --target "/w/$fmt/" > /dev/null
  done
done

# ---- archives ---------------------------------------------------------------------------------------------------
archive() { # <platform> <config file to ship as>
  local p=$1 a="$stage/a/$1"
  mkdir -p "$a"
  cp "$bins/$p/$(exe_name "$p" "$pkg")" "$a/"; chmod 0755 "$a/$(exe_name "$p" "$pkg")"
  cp "$stage/LICENSE" "$a/LICENSE"; chmod 0644 "$a/LICENSE"
  if [ -f "$2" ]; then cp "$2" "$a/$form.toml.example"; chmod 0644 "$a/$form.toml.example"; fi
  if [ "${p%%_*}" = windows ]; then
    (cd "$a" && rm -f x.zip && zip -qX "$stage/archives/${pkg}_${ver}_$p.zip" ./*)
  else
    tar --no-xattrs --no-mac-metadata --format=ustar --uid 0 --gid 0 --uname root --gname root -czf "$stage/archives/${pkg}_${ver}_$p.tar.gz" -C "$a" .
  fi
}
for p in linux_amd64 linux_arm64 darwin_arm64; do have $p && archive $p "$files/$form.toml"; done
have freebsd_amd64 && archive freebsd_amd64 "$files/$form.toml.sample"
if have windows_amd64; then archive windows_amd64 "$files/$form.windows.toml"; else missing+=(windows_amd64); fi
have darwin_arm64 || missing+=(darwin_arm64)

# ---- FreeBSD pkg ------------------------------------------------------------------------------------------------
if have freebsd_amd64; then
  fb="$stage/fbroot"
  install -d "$fb/usr/local/bin" "$fb/usr/local/etc/imagenext" "$fb/usr/local/share/licenses/$pkg" "$fb/var/db/imagenext"
  install -m 0755 "$bins/freebsd_amd64/$pkg" "$fb/usr/local/bin/$pkg"
  install -m 0644 "$files/$form.toml.sample" "$fb/usr/local/etc/imagenext/$form.toml.sample"
  install -m 0644 "$stage/LICENSE" "$fb/usr/local/share/licenses/$pkg/LICENSE"
  plist="bin/$pkg
etc/imagenext/$form.toml.sample
share/licenses/$pkg/LICENSE
@dir(root,wheel,0755) /var/db/imagenext"
  if [ "$service" = yes ]; then
    install -d "$fb/usr/local/etc/rc.d" "$fb/usr/local/etc/newsyslog.conf.d"
    install -m 0755 "$files/imagenext_$form" "$fb/usr/local/etc/rc.d/imagenext_$form"
    install -m 0644 "$files/$pkg.newsyslog.conf" "$fb/usr/local/etc/newsyslog.conf.d/$pkg.conf"
    plist="$plist
etc/rc.d/imagenext_$form
etc/newsyslog.conf.d/$pkg.conf"
  fi
  r=$(ssh_ "$FREEBSD_HOST" 'mktemp -d /tmp/inxpkg.XXXXXX')
  tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 -cf - -C "$fb" . | ssh_ "$FREEBSD_HOST" "mkdir $r/root $r/out && tar -xpf - -C $r/root"
  printf '%s\n' "$plist" | ssh_ "$FREEBSD_HOST" "cat > $r/plist"
  for abi in $FREEBSD_PKG_ABIS; do
  ssh_ "$FREEBSD_HOST" "cat > $r/manifest" <<EOF
name: $pkg
version: "$fbver"
origin: graphics/$pkg
comment: "$summary"
desc: <<EOD
$summary.
Configuration: copy /usr/local/etc/imagenext/$form.toml.sample to $form.toml and edit it.
Manual: https://imagenext.net/en/$form/
EOD
maintainer: packages@imagenext.net
www: $HOMEPAGE
prefix: /usr/local
abi: "$abi"
licenselogic: single
licenses: [MIT]
categories: [graphics]
EOF
  ssh_ "$FREEBSD_HOST" "pkg create -M $r/manifest -p $r/plist -r $r/root -o $r/out"
  mkdir -p "$stage/freebsd/$abi"
  ssh_ "$FREEBSD_HOST" "cat $r/out/$pkg-$fbver.pkg && rm $r/out/$pkg-$fbver.pkg" > "$stage/freebsd/$abi/$pkg-$fbver.pkg"
  done
  ssh_ "$FREEBSD_HOST" "rm -rf $r"
else
  missing+=(freebsd_amd64)
fi

# ---- into the input tree ----------------------------------------------------------------------------------------
d="$PKGSITE_IN/$pkg/$ver"
rm -rf "$d"; mkdir -p "$d/archives"
echo "$summary" > "$PKGSITE_IN/$pkg/description"
cp "$stage"/archives/* "$d/archives/"
(cd "$d/archives" && shasum -a 256 -- * > ../SHA256SUMS)
if ls "$stage"/deb/*.deb > /dev/null 2>&1; then mkdir -p "$d/deb/any" && cp "$stage"/deb/*.deb "$d/deb/any/"; fi
if ls "$stage"/rpm/*.rpm > /dev/null 2>&1; then mkdir -p "$d/rpm/any" && cp "$stage"/rpm/*.rpm "$d/rpm/any/"; fi
if [ -d "$stage/freebsd" ] && ls "$stage"/freebsd/*/*.pkg > /dev/null 2>&1; then cp -R "$stage/freebsd" "$d/"; fi
echo "$rev" > "$stage/commit"
(cd "$d" && find . -type f | sort)
[ ${#missing[@]} -eq 0 ] || log "$pkg $ver: no binary for: ${missing[*]}"
