#!/usr/bin/env bash
# Package the Apache or nginx module of every distribution build-modules.sh produced, with the bundled converter, and
# put them into the site generator's input tree ($PKGSITE_IN/<package>/<version>/, replaced as a whole).
#   package-module.sh apache|nginx <version> [rev]
#
# Packages (docs/en/guide/install.md; the modules' get-started pages):
#   apache  deb libapache2-mod-imagenext (enabled with apache2-maintscript-helper, as Debian's modules are)
#           rpm mod_imagenext (/etc/httpd/conf.modules.d/10-imagenext.conf)
#           FreeBSD ap24-mod_imagenext (modules.d/280_mod_imagenext.conf copied from its .sample, as ports' @sample does)
#   nginx   deb libnginx-mod-http-imagenext (/etc/nginx/modules-enabled/50-mod-http-imagenext.conf)
#           rpm nginx-module-imagenext (/usr/share/nginx/modules/mod-http-imagenext.conf)
# Each bundles the static converter at its own path, /usr/libexec/imagenext/<apache|nginx>/imagenext-convert
# (FreeBSD /usr/local/libexec/...; build-bins.sh <platform> <rev> imagenext-convert), so both modules can be installed
# on one machine, and depends on the exact web server interface it was built for (BUILDINFO), never on imagenext-batch
# or on the other module. Every build goes to its own deb/<suite>/ or rpm/<release>/.
# rpm: also the SELinux policy module imagenext.cil (build-selinux.sh <rev>; packaging/files/selinux/), loaded with
# semodule. FreeBSD nginx: an archive per nginx version (download/<package>/<version>/), not a pkg.
# Removing a module while the configuration still uses its directives stops the web server at its next start: the
# remove scripts warn about it (they do not edit the administrator's files).
# RELEASE (default 1) is the package release (deb 1.0.0-<RELEASE>, rpm 1.0.0-<RELEASE>).
set -euo pipefail
. "$(dirname "$0")/common.sh"
kind=${1:?usage: package-module.sh apache|nginx <version> [rev]}
ver=${2:?usage: package-module.sh apache|nginx <version> [rev]}
rev=$(rev_id "${3:-HEAD}")
s=$(short "$rev")
rel=${RELEASE:-1}
if [ "$rel" -gt 1 ]; then fbver="${ver}_$((rel - 1))"; else fbver=$ver; fi   # FreeBSD: PORTREVISION
case "$kind" in
apache) crate=imagenext-ffi; deb=libapache2-mod-imagenext; rpm=mod_imagenext; fbsd=ap24-mod_imagenext
  summary="image/next for Apache: serves WebP and AVIF versions of a site's images (mod_imagenext)" ;;
nginx) crate=imagenext-ffi; deb=libnginx-mod-http-imagenext; rpm=nginx-module-imagenext; fbsd=""
  summary="image/next for nginx: serves WebP and AVIF versions of a site's images (ngx_http_imagenext_module)" ;;
*) die "kind is apache or nginx" ;;
esac
builds="$REL_WORK/modules/$s/$kind"
[ -d "$builds" ] || die "nothing built in $builds (build-modules.sh)"
files="$REL_WORK/stage/module-files-$s-$kind"   # per kind: a directory docker just mounted is not reused
rm -rf "$files"; mkdir -p "$files"
git -C "$REPO_DIR" archive "$rev" packaging/files/apache packaging/files/nginx packaging/files/selinux |
  tar -xf - -C "$files" --strip-components 2
conv_dst=/usr/libexec/imagenext/$kind/imagenext-convert
selinux="$REL_WORK/selinux/$s/imagenext.cil"   # build-selinux.sh <rev>
[ -s "$selinux" ] || die "no SELinux policy $selinux (build-selinux.sh $s)"
stage="$REL_WORK/stage/$kind-$ver"
rm -rf "$stage"; mkdir -p "$stage"
git -C "$REPO_DIR" show "$rev:LICENSE" > "$stage/LICENSE"
d_in="$PKGSITE_IN"

# Remove scripts: warn when the configuration still uses the module's directives (deb: prerm remove, also when
# `apt full-upgrade` removes the module for a new nginx; rpm: %preun with $1 = 0). The web server would refuse to start
# or reload with them, and the package must not edit the administrator's files.
warn_fn='inx_warn() { # <web server> <manual section> <files...>
  ws=$1; sec=$2; shift 2
  [ $# -gt 0 ] || return 0
  {
    echo "WARNING (image/next): the $ws module is being removed, but these files still use its directives:"
    for f in "$@"; do echo "    $f"; done
    echo "$ws will not start or reload with them. Remove those lines (or install the module again), then reload $ws."
    echo "Manual: https://imagenext.net/en/$sec/"
  } >&2
}'
nginx_warn='inx_warn nginx nginx-module $(grep -rlsE '"'"'^[[:space:]]*imagenext([[:space:]]|[{;]|$)'"'"' /etc/nginx 2>/dev/null | head -n 10)'
# Lines inside <IfModule imagenext_module> are harmless, but telling them apart needs a parser: list every file.
apache_warn='inx_warn Apache apache-module $(grep -rliE '"'"'^[[:space:]]*ImageNext[A-Za-z]*[[:space:]]'"'"' /etc/apache2 /etc/httpd 2>/dev/null |
  grep -vE '"'"'/(mods-available/imagenext\.(conf|load)|conf\.modules\.d/10-imagenext\.conf)$'"'"' | head -n 10)'
for k in nginx apache; do
  if [ $k = nginx ]; then w=$nginx_warn; else w=$apache_warn; fi
  printf '%s\n' '#!/bin/sh' '# deb: remove | upgrade ...; rpm: $1 = 0 (erase) or 1 (upgrade). Warn only when the module goes.' \
    'case "$1" in remove|deconfigure|0) ;; *) exit 0 ;; esac' "$warn_fn" '# shellcheck disable=SC2046' "$w" 'exit 0' \
    > "$stage/$k-preun.sh"
done

# Debian maintainer scripts for Apache (apache2-maintscript-helper: enable on install, disable on removal).
# On an upgrade, a graceful reload makes Apache load the new module (the parent unloads its modules and reads them
# again; a running request is not cut). apache2_reload tests the configuration first and does nothing when Apache is
# stopped. The converter needs nothing: it is started for each conversion, so the next one is the new binary.
cat > "$stage/apache-postinst.sh" <<'EOF'
#!/bin/sh
set -e
if [ -e /usr/share/apache2/apache2-maintscript-helper ]; then
  . /usr/share/apache2/apache2-maintscript-helper
  apache2_invoke enmod imagenext || exit 1
  if [ "$1" = configure ] && [ -n "$2" ]; then apache2_reload reload || true; fi
fi
EOF
{
  printf '%s\n' '#!/bin/sh' 'if [ "$1" = remove ]; then' "$warn_fn" '# shellcheck disable=SC2046' "$apache_warn" 'fi'
  cat <<'EOF'
set -e
if [ "$1" = remove ] && [ -e /usr/share/apache2/apache2-maintscript-helper ]; then
  . /usr/share/apache2/apache2-maintscript-helper
  apache2_invoke dismod imagenext || exit 1
fi
EOF
} > "$stage/apache-prerm.sh"

# Debian: enable the module on the first install (as Debian's libnginx-mod-* packages do); a link the
# administrator removed stays removed on upgrades. Removing the package removes the link.
# On an upgrade, nginx must start a new master to load the new module: `nginx -s reload` keeps the module it loaded
# first (dlopen of the same path returns the one already loaded; tested on Debian 13). The online upgrade (USR2, then
# QUIT to the old master) does it without dropping a connection, as Debian's nginx package does for itself; a restart
# is the fallback. Nothing happens when nginx is stopped or its configuration does not pass `nginx -t`.
cat > "$stage/nginx-postinst.sh" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ] && [ -z "$2" ]; then
  mkdir -p /etc/nginx/modules-enabled
  ln -sf /usr/share/nginx/modules-available/mod-http-imagenext.conf /etc/nginx/modules-enabled/50-mod-http-imagenext.conf
fi
if [ "$1" = configure ] && [ -n "$2" ] && invoke-rc.d --quiet nginx status >/dev/null 2>&1; then
  if nginx -t -q >/dev/null 2>&1; then
    invoke-rc.d nginx upgrade >/dev/null 2>&1 || invoke-rc.d nginx restart || true
  else
    echo "image/next: nginx -t failed, so nginx keeps the previous module until it is restarted." >&2
  fi
fi
EOF
cat > "$stage/nginx-postrm.sh" <<'EOF'
#!/bin/sh
set -e
case "$1" in remove|purge) rm -f /etc/nginx/modules-enabled/50-mod-http-imagenext.conf ;; esac
EOF

# rpm: the SELinux policy module (packaging/files/selinux/: rpm-post.sh, rpm-postun.sh; the same in package.sh).
cp "$selinux" "$stage/imagenext.cil"
{ echo '#!/bin/sh'; cat "$files/selinux/rpm-post.sh"; echo 'exit 0'; } > "$stage/rpm-post.sh"
# rpm upgrades: %pre ($1 = 2) leaves a mark and %posttrans (which cannot tell an install from an upgrade) reloads the
# running web server after a configuration test. httpd's reload is graceful and loads the new module; nginx needs a new
# master (nginx-upgrade from the distribution's nginx package, a restart if that fails). See the deb scripts above.
for k in apache nginx; do
  printf '%s\n' '#!/bin/sh' \
    "if [ \"\$1\" -ge 2 ] 2>/dev/null; then mkdir -p /run/imagenext && touch /run/imagenext/upgraded-$k; fi" 'exit 0' \
    > "$stage/$k-pre.sh"
done
cat > "$stage/apache-posttrans.sh" <<'EOF'
#!/bin/sh
[ -e /run/imagenext/upgraded-apache ] || exit 0
rm -f /run/imagenext/upgraded-apache
if systemctl -q is-active httpd 2>/dev/null; then
  if httpd -t >/dev/null 2>&1; then systemctl reload httpd || :
  else echo "image/next: httpd -t failed, so httpd keeps the previous module until it is reloaded." >&2; fi
fi
exit 0
EOF
cat > "$stage/nginx-posttrans.sh" <<'EOF'
#!/bin/sh
[ -e /run/imagenext/upgraded-nginx ] || exit 0
rm -f /run/imagenext/upgraded-nginx
if systemctl -q is-active nginx 2>/dev/null; then
  if nginx -t -q >/dev/null 2>&1; then
    { [ -x /usr/bin/nginx-upgrade ] && /usr/bin/nginx-upgrade >/dev/null 2>&1; } || systemctl restart nginx || :
  else echo "image/next: nginx -t failed, so nginx keeps the previous module until it is restarted." >&2; fi
fi
exit 0
EOF
{ echo '#!/bin/sh'; cat "$files/selinux/rpm-postun.sh"; echo 'exit 0'; } > "$stage/rpm-postun.sh"
rpm_selinux() { # <kind> <package>: the rpm's own copy of the policy and the scripts (nfpm contents continue)
  cat <<EOF
  - src: ../imagenext.cil
    dst: /usr/share/selinux/packages/imagenext/$2/imagenext.cil
    file_info: { mode: 0644 }
scripts:
  preinstall: ../$1-pre.sh
  postinstall: ../rpm-post.sh
  preremove: ../$1-preun.sh
  postremove: ../rpm-postun.sh
EOF
}

declare -A outname=()
for b in "$builds"/*/; do
  b=${b%/}; t=$(basename "$b")
  [ -s "$b/BUILDINFO" ] || { log "$t: no BUILDINFO, skipped"; continue; }
  format="" repo="" depends="" webserver="" arch="" depends_origin="" depends_version=""
  # shellcheck disable=SC1091
  . "$b/BUILDINFO"
  so=$(ls "$b"/*.so | head -n1)
  case "$format" in
  freebsd) conv="$REL_WORK/bin/$s/freebsd_amd64/imagenext-convert" ;;
  *) conv="$REL_WORK/bin/$s/linux_$arch/imagenext-convert" ;;
  esac
  [ -s "$conv" ] || { log "$t: no converter $conv, skipped"; continue; }
  w="$stage/$t"; mkdir -p "$w/out"
  cp "$so" "$w/module.so"; cp "$conv" "$w/imagenext-convert"; cp "$stage/LICENSE" "$w/"
  log "$t: $format $repo ($webserver) depends: ${depends:-$depends_origin $depends_version}"

  if [ "$format" = freebsd ]; then
    if [ "$kind" = nginx ]; then
      # An archive per nginx version (FreeBSD's nginx package has no ABI dependency a pkg could pin safely).
      a="nginx-module-imagenext_${ver}_freebsd_amd64_nginx-${webserver#nginx-}"
      install -d "$w/$a"
      install -m 0755 "$w/module.so" "$w/$a/ngx_http_imagenext_module.so"
      install -m 0755 "$w/imagenext-convert" "$w/$a/imagenext-convert"
      install -m 0644 "$w/LICENSE" "$w/$a/LICENSE"
      sed "s/@NGINX@/${webserver#nginx-}/g; s/@ABI@/${FREEBSD_PKG_ABIS// /, }/g" "$files/nginx/freebsd/INSTALL.txt" > "$w/$a/INSTALL.txt"
      mkdir -p "$stage/in/archives"
      tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 -czf "$stage/in/archives/$a.tar.gz" -C "$w" "$a"
      outname[$rpm]=1
      continue
    fi
    fb="$w/root"
    install -d "$fb/usr/local/libexec/apache24" "$fb/usr/local/libexec/imagenext/apache" "$fb/usr/local/etc/apache24/modules.d" \
      "$fb/usr/local/share/licenses/$fbsd" "$fb/var/db/imagenext"
    install -m 0755 "$w/module.so" "$fb/usr/local/libexec/apache24/mod_imagenext.so"
    install -m 0755 "$w/imagenext-convert" "$fb/usr/local/libexec/imagenext/apache/imagenext-convert"
    install -m 0644 "$files/apache/freebsd/280_mod_imagenext.conf.sample" "$fb/usr/local/etc/apache24/modules.d/"
    install -m 0644 "$w/LICENSE" "$fb/usr/local/share/licenses/$fbsd/LICENSE"
    r=$(ssh_ "$FREEBSD_HOST" 'mktemp -d /tmp/inxpkg.XXXXXX')
    tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 -cf - -C "$fb" . | ssh_ "$FREEBSD_HOST" "mkdir $r/root $r/out && tar -xpf - -C $r/root"
    ssh_ "$FREEBSD_HOST" "cat > $r/plist" <<EOF
libexec/apache24/mod_imagenext.so
libexec/imagenext/apache/imagenext-convert
etc/apache24/modules.d/280_mod_imagenext.conf.sample
share/licenses/$fbsd/LICENSE
@dir(root,wheel,0755) /var/db/imagenext
EOF
    for abi in $FREEBSD_PKG_ABIS; do
    ssh_ "$FREEBSD_HOST" "cat > $r/manifest" <<EOF
name: $fbsd
version: "$fbver"
origin: www/mod_imagenext
comment: "$summary"
desc: <<EOD
$summary.
The package installs /usr/local/etc/apache24/modules.d/280_mod_imagenext.conf, which loads the module.
It does nothing until a virtual host says "ImageNext On". Manual: https://imagenext.net/en/apache-module/
Built for $webserver.
EOD
maintainer: packages@imagenext.net
www: $HOMEPAGE
prefix: /usr/local
abi: "$abi"
licenselogic: single
licenses: [MIT]
categories: [www]
deps: { apache24: { origin: "$depends_origin", version: "$depends_version" } }
scripts: {
  post-install: <<EOS
f=/usr/local/etc/apache24/modules.d/280_mod_imagenext.conf
[ -e "\$f" ] || cp "\$f.sample" "\$f"
EOS
  pre-deinstall: <<EOS
l=\$(grep -rliE '^[[:space:]]*ImageNext[A-Za-z]*[[:space:]]' /usr/local/etc/apache24 2>/dev/null | grep -v '/modules.d/280_mod_imagenext' | head -n 10)
if [ -n "\$l" ]; then
  echo "WARNING (image/next): the Apache module is being removed, but these files still use its directives:" >&2
  echo "\$l" | sed 's/^/    /' >&2
  echo "Apache will not start or reload with them. Remove those lines, then reload Apache." >&2
fi
f=/usr/local/etc/apache24/modules.d/280_mod_imagenext.conf
if cmp -s "\$f" "\$f.sample"; then rm -f "\$f"; fi
EOS
}
EOF
    ssh_ "$FREEBSD_HOST" "pkg create -M $r/manifest -p $r/plist -r $r/root -o $r/out"
    mkdir -p "$stage/in/freebsd/$abi"
    ssh_ "$FREEBSD_HOST" "cat $r/out/$fbsd-$fbver.pkg && rm $r/out/$fbsd-$fbver.pkg" > "$stage/in/freebsd/$abi/$fbsd-$fbver.pkg"
    done
    ssh_ "$FREEBSD_HOST" "rm -rf $r"
    outname[$fbsd]=1
    continue
  fi

  if [ "$format" = deb ]; then name=$deb; else name=$rpm; fi
  outname[$name]=1
  {
    cat <<EOF
name: $name
arch: $arch
platform: linux
version: $ver
release: $rel
section: httpd
priority: optional
maintainer: $MAINTAINER
vendor: image/next
homepage: $HOMEPAGE
license: MIT
description: |-
  $summary.
  Loaded by the package; it does nothing until a site turns it on. Built for $webserver.
  Bundles the converter $conv_dst. Manual: https://imagenext.net/en/$kind-module/
depends:
EOF
    echo "$depends" | tr ',' '\n' | sed 's/^ *//; /^$/d; s/.*/  - "&"/'
    cat <<EOF
contents:
  - src: imagenext-convert
    dst: $conv_dst
    file_info: { mode: 0755 }
  - dst: /var/lib/imagenext
    type: dir
    file_info: { mode: 0755 }
  - src: LICENSE
    dst: /usr/share/doc/$name/copyright
    file_info: { mode: 0644 }
EOF
    case "$kind/$format" in
    apache/deb) cat <<EOF
  - src: module.so
    dst: /usr/lib/apache2/modules/mod_imagenext.so
    file_info: { mode: 0644 }
  - src: $files/apache/debian/imagenext.load
    dst: /etc/apache2/mods-available/imagenext.load
    type: config
    file_info: { mode: 0644 }
  - src: $files/apache/debian/imagenext.conf
    dst: /etc/apache2/mods-available/imagenext.conf
    type: config
    file_info: { mode: 0644 }
scripts:
  postinstall: ../apache-postinst.sh
  preremove: ../apache-prerm.sh
EOF
    ;;
    apache/rpm) cat <<EOF
  - src: module.so
    dst: /usr/lib64/httpd/modules/mod_imagenext.so
    file_info: { mode: 0755 }
  - src: $files/apache/rhel/10-imagenext.conf
    dst: /etc/httpd/conf.modules.d/10-imagenext.conf
    type: config|noreplace
    file_info: { mode: 0644 }
EOF
      rpm_selinux apache $name
    ;;
    nginx/deb) cat <<EOF
  - src: module.so
    dst: /usr/lib/nginx/modules/ngx_http_imagenext_module.so
    file_info: { mode: 0644 }
  - src: $files/nginx/debian/mod-http-imagenext.conf
    dst: /usr/share/nginx/modules-available/mod-http-imagenext.conf
    file_info: { mode: 0644 }
scripts:
  postinstall: ../nginx-postinst.sh
  preremove: ../nginx-preun.sh
  postremove: ../nginx-postrm.sh
EOF
    ;;
    nginx/rpm) cat <<EOF
  - src: module.so
    dst: /usr/lib64/nginx/modules/ngx_http_imagenext_module.so
    file_info: { mode: 0755 }
  - src: $files/nginx/rpm/mod-http-imagenext.conf
    dst: /usr/share/nginx/modules/mod-http-imagenext.conf
    file_info: { mode: 0644 }
EOF
      rpm_selinux nginx $name
    ;;
    esac
    [ "$format" = rpm ] && printf 'rpm:\n  group: System Environment/Daemons\n  summary: "%s"\n  scripts:\n    posttrans: ../%s-posttrans.sh\n' "$summary" "$kind"
  } > "$w/nfpm.yaml"
  docker run --rm --user "$(id -u):$(id -g)" -v "$stage:/s" -v "$files:$files:ro" -w "/s/$t" "$NFPM_IMAGE" \
    pkg --config nfpm.yaml --packager "$format" --target /s/"$t"/out/ > /dev/null
  mkdir -p "$stage/in/$format/$repo"
  cp "$w"/out/* "$stage/in/$format/$repo/"
done

for name in "${!outname[@]}"; do
  d="$d_in/$name/$ver"
  rm -rf "$d"; mkdir -p "$d"
  echo "$summary" > "$d_in/$name/description"
  (cd "$stage/in" && find . -type f \( -name "${name}_*" -o -name "${name}-[0-9]*" \)) | while read -r f; do
    mkdir -p "$d/$(dirname "$f")"; cp "$stage/in/$f" "$d/$f"
  done
  echo "== $name $ver"; (cd "$d" && find . -type f | sort)
done
