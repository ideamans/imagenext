#!/usr/bin/env bash
# Generate the static site of pkg.imagenext.net from release artifacts.
#
# Runs inside the pkgsite container (see Dockerfile and build.sh); every run rebuilds /out from /in.
#   /in    input tree (read-only), layout in README.md
#   /out   the site (emptied first)
#   /keys  signing-key.asc, passphrase, freebsd-pkg.pub (read-only)
# The FreeBSD repositories are signed afterwards on a FreeBSD host (freebsd-sign.sh): pkg repo has no Linux build.
set -euo pipefail

IN=${IN:-/in}
OUT=${OUT:-/out}
KEYS=${KEYS:-/keys}
STATIC=${STATIC:-/usr/local/share/pkgsite/static}
SITE_URL=${SITE_URL:-https://pkg.imagenext.net}
SUITES=${SUITES:-"bookworm trixie jammy noble"}
DEB_ARCHES=${DEB_ARCHES:-"amd64 arm64"}
# 2023 = Amazon Linux 2023: its own directory, because the modules need their own build there (its httpd and nginx
# differ from el9). Static programs (rpm/any) go to every release, 2023 included.
EL_RELEASES=${EL_RELEASES:-"8 9 10 2023"}
RPM_ARCHES=${RPM_ARCHES:-"x86_64 aarch64"}
# Releases that dnf expands $releasever to but that we serve from an EL build: "<releasever>:<el>".
# Empty by default (set "none" for none when overriding); e.g. "2023:9" served Amazon Linux from el9.
EL_ALIASES=${EL_ALIASES-}
FREEBSD_ABIS=${FREEBSD_ABIS:-"FreeBSD:14:amd64 FreeBSD:14:aarch64 FreeBSD:15:amd64 FreeBSD:15:aarch64"}
PROTOTYPE=${PROTOTYPE:-0}
# Fixed so that a rerun of the same input gives the same Release / repomd dates; override per release.
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(date +%s)}
export SOURCE_DATE_EPOCH

log() { printf '%s\n' "pkgsite: $*" >&2; }
die() { log "error: $*"; exit 1; }

[ -d "$IN" ] || die "no input directory $IN"
[ -f "$KEYS/signing-key.asc" ] || die "no $KEYS/signing-key.asc"
[ -f "$KEYS/passphrase" ] || die "no $KEYS/passphrase"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
export GNUPGHOME="$WORK/gnupg"
export GPG_TTY=/dev/null  # rpmsign warns when it cannot set it
mkdir -m 700 "$GNUPGHOME"
echo allow-loopback-pinentry > "$GNUPGHOME/gpg-agent.conf"
GPG=(gpg --batch --quiet --pinentry-mode loopback --passphrase-file "$KEYS/passphrase")
"${GPG[@]}" --import "$KEYS/signing-key.asc" 2>/dev/null
FPR=$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr/{print $10; exit}')
[ -n "$FPR" ] || die "signing key did not import"
log "signing with $FPR"
sign_detached() { "${GPG[@]}" --yes --local-user "$FPR" --digest-algo SHA512 --armor --detach-sign --output "$2" "$1"; }
sign_clear() { "${GPG[@]}" --yes --local-user "$FPR" --digest-algo SHA512 --clearsign --output "$2" "$1"; }

find "$OUT" -mindepth 1 -delete 2>/dev/null || true
mkdir -p "$OUT"/{apt,rpm/el,freebsd,download,packages}
META="$WORK/meta"
mkdir -p "$META"

# Place a file by hard link (the same .deb in four suites costs its size once; rsync -H keeps that).
place() { mkdir -p "$(dirname "$2")"; ln -f "$1" "$2" 2>/dev/null || cp -f "$1" "$2"; }
expand() { # expand "any" to the full list
  if [ "$1" = any ]; then echo "$2"; else echo "$1"; fi
}
version_sort() { sort -V; }

# ---- packages -------------------------------------------------------------------------------------------
for pdir in "$IN"/*/; do
  [ -d "$pdir" ] || continue
  pkg=$(basename "$pdir")
  case "$pkg" in .* | _*) continue ;; esac
  mkdir -p "$META/$pkg"
  [ -f "$pdir/description" ] && head -n1 "$pdir/description" > "$META/$pkg/description"
  versions=$(find "$pdir" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | version_sort)
  [ -n "$versions" ] || { log "skip $pkg: no versions"; continue; }
  printf '%s\n' $versions > "$META/$pkg/versions"
  for ver in $versions; do
    vdir="$pdir$ver"
    dl="$OUT/download/$pkg/$ver"
    mkdir -p "$dl"
    log "$pkg $ver"

    # archives (and anything else meant for the download directory)
    if [ -d "$vdir/archives" ]; then
      find "$vdir/archives" -maxdepth 1 -type f ! -name 'SHA256SUMS*' -exec cp -f {} "$dl/" \;
    fi
    # a SHA256SUMS that came with the release must agree with the archives
    for sums in "$vdir/SHA256SUMS" "$vdir/archives/SHA256SUMS"; do
      [ -f "$sums" ] || continue
      (cd "$dl" && sha256sum --quiet --ignore-missing -c "$sums") || die "$pkg $ver: $sums does not match the archives"
    done

    # rpm: sign a copy, then place per release and architecture
    if [ -d "$vdir/rpm" ]; then
      for rdir in "$vdir"/rpm/*/; do
        rel=$(basename "$rdir")
        for f in "$rdir"*.rpm; do
          [ -f "$f" ] || continue
          s="$WORK/rpm/$rel/$(basename "$f")"
          mkdir -p "$(dirname "$s")"
          cp -f "$f" "$s"
          rpmsign --addsign --define "_gpg_name $FPR" --define "_gpg_path $GNUPGHOME" \
            --define "_gpg_sign_cmd_extra_args --pinentry-mode loopback --passphrase-file $KEYS/passphrase --digest-algo sha512" \
            "$s" > /dev/null
          name=$(rpm -qp --nosignature --qf '%{NAME}' "$s")
          arch=$(rpm -qp --nosignature --qf '%{ARCH}' "$s")
          echo "$name" >> "$META/$pkg/rpmnames"
          for r in $(expand "$rel" "$EL_RELEASES"); do
            echo "$r" >> "$META/$pkg/rels"
            if [ "$arch" = noarch ]; then arches=$RPM_ARCHES; else arches=$arch; fi
            for a in $arches; do place "$s" "$OUT/rpm/el/$r/$a/Packages/$(basename "$s")"; done
          done
          [ "$rel" = any ] && cp -f "$s" "$dl/"
        done
      done
    fi

    # deb: place per suite; Depends and the rest of the control file go into Packages as they are
    if [ -d "$vdir/deb" ]; then
      for sdir in "$vdir"/deb/*/; do
        suite=$(basename "$sdir")
        for f in "$sdir"*.deb; do
          [ -f "$f" ] || continue
          name=$(dpkg-deb -f "$f" Package)
          echo "$name" >> "$META/$pkg/debnames"
          [ -s "$META/$pkg/description" ] || dpkg-deb -f "$f" Description | head -n1 > "$META/$pkg/description"
          for s in $(expand "$suite" "$SUITES"); do
            echo "$s" >> "$META/$pkg/suites"
            place "$f" "$OUT/apt/pool/$s/main/$name/$(basename "$f")"
          done
          [ "$suite" = any ] && cp -f "$f" "$dl/"
        done
      done
    fi

    # FreeBSD pkg files, indexed and signed later by freebsd-sign.sh
    if [ -d "$vdir/freebsd" ]; then
      for adir in "$vdir"/freebsd/*/; do
        abi=$(basename "$adir")
        for f in "$adir"*.pkg; do
          [ -f "$f" ] || continue
          echo "$abi" >> "$META/$pkg/abis"
          basename "$f" | sed 's/-[^-]*\.pkg$//' >> "$META/$pkg/bsdnames"
          place "$f" "$OUT/freebsd/$abi/All/$(basename "$f")"
        done
      done
    fi

    # checksums of everything in the download directory, signed
    if [ -n "$(ls -A "$dl")" ]; then
      (cd "$dl" && find . -maxdepth 1 -type f ! -name 'SHA256SUMS*' ! -name index.html -printf '%f\n' | sort |
        xargs -r sha256sum > SHA256SUMS)
      sign_detached "$dl/SHA256SUMS" "$dl/SHA256SUMS.asc"
    fi
  done
  latest=$(tail -n1 "$META/$pkg/versions")
  ln -sfn "$latest" "$OUT/download/$pkg/latest"
  for f in rpmnames debnames bsdnames suites rels abis; do
    [ -f "$META/$pkg/$f" ] && sort -u -V -o "$META/$pkg/$f" "$META/$pkg/$f"
  done
  [ -f "$META/$pkg/description" ] || : > "$META/$pkg/description"
done

# ---- apt ------------------------------------------------------------------------------------------------
cd "$OUT/apt"
for suite in $SUITES; do
  mkdir -p "pool/$suite"
  for arch in $DEB_ARCHES; do
    d="dists/$suite/main/binary-$arch"
    mkdir -p "$d"
    apt-ftparchive --arch "$arch" packages "pool/$suite" > "$d/Packages"
    gzip -9n < "$d/Packages" > "$d/Packages.gz"
    xz -9 < "$d/Packages" > "$d/Packages.xz"
  done
  apt-ftparchive \
    -o APT::FTPArchive::Release::Origin="image/next" \
    -o APT::FTPArchive::Release::Label="image/next" \
    -o APT::FTPArchive::Release::Suite="$suite" \
    -o APT::FTPArchive::Release::Codename="$suite" \
    -o APT::FTPArchive::Release::Architectures="$DEB_ARCHES" \
    -o APT::FTPArchive::Release::Components="main" \
    -o APT::FTPArchive::Release::Description="image/next packages for $suite" \
    release "dists/$suite" > "$WORK/Release"
  mv "$WORK/Release" "dists/$suite/Release"
  sign_clear "dists/$suite/Release" "dists/$suite/InRelease"
  "${GPG[@]}" --yes --local-user "$FPR" --digest-algo SHA512 --armor --detach-sign \
    --output "dists/$suite/Release.gpg" "dists/$suite/Release"
done
cd - > /dev/null

# ---- rpm ------------------------------------------------------------------------------------------------
# Advisories (<input>/.advisories/*.txt, README.md) become updateinfo.xml, so that `dnf upgrade --security` and
# dnf-automatic's `upgrade_type = security` pick up a security release. An advisory lists rpm names and the version
# that fixes it; each repository gets the advisories that have at least one of those packages in it. Prints the XML
# and succeeds only when there is at least one.
xml_escape() { sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g'; }
updateinfo() { # <Packages dir>
  local adv field n=0 body id type severity issued title version packages desc rpm name ver rel arch file
  [ -d "$IN/.advisories" ] || return 1
  body=$(
    for adv in "$IN"/.advisories/*.txt; do
      [ -f "$adv" ] || continue
      id=; type=; severity=; issued=; title=; version=; packages=
      while IFS= read -r field && [ -n "$field" ]; do
        case "$field" in
        id:*) id=${field#id:} ;; type:*) type=${field#type:} ;; severity:*) severity=${field#severity:} ;;
        issued:*) issued=${field#issued:} ;; title:*) title=${field#title:} ;; version:*) version=${field#version:} ;;
        packages:*) packages=${field#packages:} ;;
        esac
      done < "$adv"
      id=$(echo $id); type=$(echo $type); severity=$(echo $severity); issued=$(echo $issued); version=$(echo $version)
      title=$(echo "$title" | sed 's/^ *//')
      case "$type" in security|bugfix|enhancement) ;; *) die "$adv: type must be security, bugfix or enhancement" ;; esac
      [ -n "$id" ] && [ -n "$issued" ] && [ -n "$title" ] && [ -n "$version" ] && [ -n "$packages" ] ||
        die "$adv: id, issued, title, version and packages are required"
      desc=$(sed '1,/^$/d' "$adv")
      list=
      for rpm in "$1"/*.rpm; do
        [ -f "$rpm" ] || continue
        read -r name ver rel arch < <(rpm -qp --nosignature --qf '%{NAME} %{VERSION} %{RELEASE} %{ARCH}\n' "$rpm" 2>/dev/null)
        [ "$ver" = "$version" ] || continue
        case " $packages " in *" $name "*) ;; *) continue ;; esac
        file=$(basename "$rpm")
        list+="      <package name=\"$name\" version=\"$ver\" release=\"$rel\" epoch=\"0\" arch=\"$arch\" src=\"\"><filename>$file</filename></package>
"
      done
      [ -n "$list" ] || continue
      cat <<EOF
  <update from="packages@imagenext.net" status="stable" type="$type" version="1">
    <id>$id</id>
    <title>$(printf '%s' "$title" | xml_escape)</title>
    <issued date="$issued 00:00:00"/>
    <updated date="$issued 00:00:00"/>
    <rights>image/next</rights>
    <release>image/next</release>
$( [ "$type" = security ] && [ -n "$severity" ] && echo "    <severity>$severity</severity>" )
    <summary>$(printf '%s' "$title" | xml_escape)</summary>
    <description>$(printf '%s' "$desc" | xml_escape)</description>
    <references/>
    <pkglist>
      <collection short="image/next">
        <name>image/next</name>
$list      </collection>
    </pkglist>
  </update>
EOF
    done
  )
  [ -n "$body" ] || return 1
  printf '<?xml version="1.0" encoding="UTF-8"?>\n<updates>\n%s\n</updates>\n' "$body" | sed '/^$/d'
}

for rel in $EL_RELEASES; do
  for arch in $RPM_ARCHES; do
    d="$OUT/rpm/el/$rel/$arch"
    mkdir -p "$d/Packages"
    createrepo_c --quiet --revision "$SOURCE_DATE_EPOCH" --set-timestamp-to-revision "$d" > /dev/null
    if updateinfo "$d/Packages" > "$WORK/updateinfo.xml"; then
      modifyrepo_c --mdtype=updateinfo "$WORK/updateinfo.xml" "$d/repodata" > /dev/null
    fi
    sign_detached "$d/repodata/repomd.xml" "$d/repodata/repomd.xml.asc"
  done
done
for alias in $EL_ALIASES; do
  [ "$alias" = none ] && continue
  rm -rf "$OUT/rpm/el/${alias%%:*}"
  ln -sfn "${alias#*:}" "$OUT/rpm/el/${alias%%:*}"
done
cat > "$OUT/rpm/imagenext.repo" <<'EOF'
[imagenext]
name=image/next
baseurl=https://pkg.imagenext.net/rpm/el/$releasever/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://pkg.imagenext.net/imagenext.asc
EOF
if [ "$SITE_URL" != https://pkg.imagenext.net ]; then
  sed -i "s#https://pkg.imagenext.net#$SITE_URL#g" "$OUT/rpm/imagenext.repo"
fi

# ---- FreeBSD (unsigned until freebsd-sign.sh runs) ------------------------------------------------------
for abi in $FREEBSD_ABIS; do mkdir -p "$OUT/freebsd/$abi/All"; done
[ -f "$KEYS/freebsd-pkg.pub" ] && cp "$KEYS/freebsd-pkg.pub" "$OUT/freebsd/imagenext.pub"

# ---- keys, scripts, static ------------------------------------------------------------------------------
gpg --batch --armor --export "$FPR" > "$OUT/imagenext.asc"
cp "$STATIC/install.sh" "$STATIC/install.ps1" "$STATIC/style.css" "$STATIC/logo.svg" \
  "$STATIC/favicon.svg" "$STATIC/favicon.ico" "$OUT/"
if [ "$PROTOTYPE" = 1 ]; then
  printf 'User-agent: *\nDisallow: /\n' > "$OUT/robots.txt"
else
  printf 'User-agent: *\nAllow: /\n' > "$OUT/robots.txt"
fi
if [ "$SITE_URL" != https://pkg.imagenext.net ]; then
  sed -i "s#https://pkg.imagenext.net#$SITE_URL#g" "$OUT/install.sh" "$OUT/install.ps1"
fi

# ---- HTML -----------------------------------------------------------------------------------------------
esc() { sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g'; }
FPR_SPACED=$(echo "$FPR" | sed 's/.\{4\}/& /g; s/ $//')
ROBOTS_META=
if [ "$PROTOTYPE" = 1 ]; then ROBOTS_META='<meta name="robots" content="noindex, nofollow">
'; fi
page_head() { # title, path-to-root
  cat <<HTML
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
$ROBOTS_META<title>$1</title>
<link rel="stylesheet" href="/style.css">
<link rel="icon" href="/favicon.ico" sizes="48x48">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
</head>
<body>
HTML
  if [ "$PROTOTYPE" = 1 ]; then
    echo '<div class="banner"><strong>Prototype.</strong> This site is a test of the package distribution of image/next. The packages and the signing key are temporary; do not use them on production servers.</div>'
  fi
  echo '<header><a class="brand" href="/"><img src="/logo.svg" alt="image/next" height="28"><span>packages</span></a><nav><a href="/">Packages</a><a href="/download/">Downloads</a><a href="/#signing-key">Signing key</a></nav></header><main>'
}
page_foot() {
  echo "</main><footer>image/next packages &middot; generated $(date -u -d "@$SOURCE_DATE_EPOCH" '+%Y-%m-%d %H:%M UTC')</footer></body></html>"
}
listing() { # dir, title: a plain listing for the download tree
  local dir=$1 title=$2
  {
    page_head "$title"
    echo "<h1>$(echo "$title" | esc)</h1><table class=\"files\"><tr><th>Name</th><th>Size</th></tr>"
    [ "$dir" != "$OUT/download" ] && echo '<tr><td><a href="../">../</a></td><td></td></tr>'
    find "$dir" -mindepth 1 -maxdepth 1 ! -name index.html -printf '%f\n' | sort -V -r | while read -r n; do
      if [ -d "$dir/$n" ]; then
        echo "<tr><td><a href=\"$n/\">$n/</a></td><td></td></tr>"
      else
        echo "<tr><td><a href=\"$n\">$n</a></td><td>$(numfmt --to=iec --suffix=B "$(stat -c %s "$dir/$n")")</td></tr>"
      fi
    done
    echo '</table>'
    page_foot
  } > "$dir/index.html"
}

pkgs=$(find "$META" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | sort)

{
  page_head "image/next packages"
  echo '<h1>image/next packages</h1>'
  echo '<p>apt, dnf and FreeBSD pkg repositories, archives and install scripts for image/next. Each channel is explained on the Installation page of the image/next manual.</p>'
  echo '<table class="pkgs"><tr><th>Package</th><th>Latest</th><th>Channels</th><th>Description</th></tr>'
  for p in $pkgs; do
    m="$META/$p"
    ch=""
    [ -s "$m/debnames" ] && ch="$ch <span class=\"tag\">apt</span>"
    [ -s "$m/rpmnames" ] && ch="$ch <span class=\"tag\">dnf</span>"
    [ -s "$m/bsdnames" ] && ch="$ch <span class=\"tag\">pkg</span>"
    [ -n "$(ls -A "$OUT/download/$p/latest/" 2>/dev/null)" ] && ch="$ch <span class=\"tag\">archive</span>"
    echo "<tr><td><a href=\"/packages/$p/\"><strong>$p</strong></a></td><td>$(tail -n1 "$m/versions")</td><td>$ch</td><td>$(esc < "$m/description")</td></tr>"
  done
  echo '</table>'
  cat <<HTML
<h2>Repositories</h2>
<table class="kv">
<tr><th>apt</th><td><code>$SITE_URL/apt</code>, suites <code>${SUITES// /</code>, <code>}</code>, component <code>main</code></td></tr>
<tr><th>dnf</th><td><code>$SITE_URL/rpm/el/\$releasever/\$basearch</code> (el ${EL_RELEASES// /, }; 2023 is Amazon Linux 2023), <a href="/rpm/imagenext.repo">imagenext.repo</a></td></tr>
<tr><th>FreeBSD pkg</th><td><code>$SITE_URL/freebsd/\${ABI}</code> (${FREEBSD_ABIS// /, })</td></tr>
<tr><th>Archives</th><td><a href="/download/">/download/&lt;package&gt;/&lt;version&gt;/</a> and <code>/download/&lt;package&gt;/latest/</code></td></tr>
<tr><th>Scripts</th><td><a href="/install.sh">install.sh</a>, <a href="/install.ps1">install.ps1</a></td></tr>
</table>
<h2 id="signing-key">Signing key</h2>
<p>apt and dnf indexes, rpm packages and <code>SHA256SUMS</code> are signed with <a href="/imagenext.asc">imagenext.asc</a>:</p>
<pre>$FPR_SPACED</pre>
<p>The FreeBSD repository is signed in pkg's own format (RSA): <a href="/freebsd/imagenext.pub">freebsd/imagenext.pub</a>.</p>
HTML
  page_foot
} > "$OUT/index.html"

for p in $pkgs; do
  m="$META/$p"
  mkdir -p "$OUT/packages/$p"
  latest=$(tail -n1 "$m/versions")
  deb=$(head -n1 "$m/debnames" 2>/dev/null || true)
  rpmn=$(head -n1 "$m/rpmnames" 2>/dev/null || true)
  bsd=$(head -n1 "$m/bsdnames" 2>/dev/null || true)
  {
    page_head "$p - image/next packages"
    echo "<h1>$p</h1><p>$(esc < "$m/description")</p><p>Latest: <strong>$latest</strong></p>"
    if [ -n "$deb" ]; then
      cat <<HTML
<h2>Debian, Ubuntu (apt)</h2>
<p>Suites: ${SUITES// /, } (built for: $(paste -sd, "$m/suites" | sed 's/,/, /g'))</p>
<pre>sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL $SITE_URL/imagenext.asc | sudo tee /etc/apt/keyrings/imagenext.asc &gt; /dev/null
. /etc/os-release
sudo tee /etc/apt/sources.list.d/imagenext.sources &gt; /dev/null &lt;&lt;EOF
Types: deb
URIs: $SITE_URL/apt
Suites: \${VERSION_CODENAME}
Components: main
Signed-By: /etc/apt/keyrings/imagenext.asc
EOF
sudo apt update
sudo apt install $deb</pre>
HTML
    fi
    if [ -n "$rpmn" ]; then
      cat <<HTML
<h2>RHEL-compatible (dnf)</h2>
<p>Releases: el $(paste -sd, "$m/rels" | sed 's/,/, /g')</p>
<pre>sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo $SITE_URL/rpm/imagenext.repo
sudo dnf install $rpmn</pre>
HTML
    fi
    if [ -n "$bsd" ]; then
      cat <<HTML
<h2>FreeBSD (pkg)</h2>
<p>ABIs: $(paste -sd, "$m/abis" | sed 's/,/, /g')</p>
<pre>mkdir -p /usr/local/etc/pkg/repos /usr/local/etc/pkg/keys
fetch -o /usr/local/etc/pkg/keys/imagenext.pub $SITE_URL/freebsd/imagenext.pub
cat &gt; /usr/local/etc/pkg/repos/imagenext.conf &lt;&lt;'CONF'
imagenext: {
  url: "$SITE_URL/freebsd/\${ABI}",
  signature_type: "pubkey",
  pubkey: "/usr/local/etc/pkg/keys/imagenext.pub",
  enabled: yes
}
CONF
pkg update
pkg install $bsd</pre>
HTML
    fi
    if ls "$OUT/download/$p/latest/" 2>/dev/null | grep -qE '\.(tar\.gz|zip)$'; then
      cat <<HTML
<h2>Install script</h2>
<pre>curl -fsSL $SITE_URL/install.sh | sh -s -- $p
# without root, choose where to put it
curl -fsSL $SITE_URL/install.sh | sh -s -- $p --dir "\$HOME/bin"</pre>
<pre>&amp; ([scriptblock]::Create((irm $SITE_URL/install.ps1))) $p</pre>
HTML
    fi
    echo '<h2>Versions</h2><table class="files"><tr><th>Version</th><th>Files</th></tr>'
    tac "$m/versions" | while read -r v; do
      files=$(find "$OUT/download/$p/$v" -maxdepth 1 -type f ! -name index.html -printf '%f\n' | sort |
        while read -r f; do printf '<a href="/download/%s/%s/%s">%s</a><br>' "$p" "$v" "$f" "$f"; done)
      echo "<tr><td><a href=\"/download/$p/$v/\">$v</a></td><td>$files</td></tr>"
    done
    echo '</table>'
    page_foot
  } > "$OUT/packages/$p/index.html"
done

listing "$OUT/download" "Downloads"
for p in $pkgs; do
  listing "$OUT/download/$p" "Downloads: $p"
  while read -r v; do listing "$OUT/download/$p/$v" "Downloads: $p $v"; done < "$META/$p/versions"
done
echo '<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="robots" content="noindex"><title>Not found</title><link rel="stylesheet" href="/style.css"></head><body><main><h1>Not found</h1><p><a href="/">pkg.imagenext.net</a></p></main></body></html>' > "$OUT/404.html"

log "done: $(find "$OUT" -type f | wc -l) files"
