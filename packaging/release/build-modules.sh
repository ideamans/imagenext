#!/usr/bin/env bash
# Build the Apache and nginx modules of a revision for distributions, with what their packages must depend on.
#   build-modules.sh <rev> <kind>/<target>[@<arch>]...
#   kind/target:  apache/debian12 apache/debian13 apache/ubuntu2204 apache/ubuntu2404
#                 apache/alma8 apache/alma9 apache/alma10 apache/al2023           (imagenext-build/module-* images)
#                 apache/freebsd                                                    (on $FREEBSD_HOST, ports' apache24)
#                 nginx/debian-bookworm nginx/debian-trixie nginx/ubuntu-jammy nginx/ubuntu-noble
#                 nginx/almalinux-8 nginx/almalinux-9 nginx/almalinux-10 nginx/amazonlinux-2023
#                                                                (modules/nginx/build-in-container.sh, distro images)
#                 nginx/freebsd                         (on $FREEBSD_HOST, the pkg nginx: build-freebsd.sh)
#   arch:         amd64 (default; docker on $AMD64_HOST) | arm64 (docker here; Apache needs the module-* image built
#                 here too: prototype/builders/build-all.sh module <tag>...)
# Output: $REL_WORK/modules/<commit12>/<kind>/<target>_<arch>/ with the .so and BUILDINFO, a shell fragment:
#   format=deb|rpm|freebsd  repo=<suite | EL release | ABI>  depends="<package dependencies>"  webserver=<version>
set -euo pipefail
. "$(dirname "$0")/common.sh"
rev=$(rev_id "${1:?usage: build-modules.sh <rev> <kind>/<target>[@arch]...}")
shift
s=$(short "$rev")
src=$("$RELEASE_DIR/src.sh" "$rev")

# Runs after the build, in the same container: what the package must depend on (format, repo, depends).
read -r -d '' probe <<'PROBE' || true
glibc=$(objdump -T "$SO" 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n1)
. /etc/os-release
case "$ID" in
debian|ubuntu)
  echo "format=deb"; echo "repo=$VERSION_CODENAME"
  if [ "$KIND" = apache ]; then
    api=$(dpkg-query -W -f '${Provides}' apache2-bin | tr ',' '\n' | grep -o 'apache2-api-[0-9]*$' | head -n1)
    echo "webserver=apache2-$(dpkg-query -W -f '${Version}' apache2-bin)"
    echo "depends=\"$api, libc6 (>= $glibc)\""
  else
    abi=$(dpkg-query -W -f '${Provides}' nginx | tr ',' '\n' | grep -o 'nginx-abi-[0-9.]*-[0-9]*' | head -n1)
    echo "webserver=nginx-$(dpkg-query -W -f '${Version}' nginx)"
    # Without nginx-abi-*: the same upstream version, any distribution revision of it
    up=$(dpkg-query -W -f '${Version}' nginx | sed 's/-[^-]*$//')
    echo "depends=\"${abi:-nginx (>= $up), nginx (<< $up.999)}, libc6 (>= $glibc)\""
  fi ;;
*)
  case "$ID" in amzn) rel=2023 ;; *) rel=${VERSION_ID%%.*} ;; esac
  echo "format=rpm"; echo "repo=$rel"
  if [ "$KIND" = apache ]; then
    # httpd-core since EL9 / AL2023; EL8's httpd provides the MMN itself
    hp=$(rpm -q --whatprovides httpd-mmn | head -n1)
    mmn=$(rpm -q --provides "$hp" | grep -E '^httpd-mmn = [0-9]+[a-z]' | head -n1)
    echo "webserver=$hp"
    echo "depends=\"$mmn, glibc >= $glibc\""
  else
    abi=$(rpm -q --provides nginx | grep -E '^nginx\(abi\) = ' | head -n1)
    echo "webserver=$(rpm -q nginx)"
    # Without nginx(abi) (EL8): the same upstream version, any distribution release of it
    ep=$(rpm -q --qf '%{EPOCH}' nginx | sed 's/(none)/0/'); v=$(rpm -q --qf '%{VERSION}' nginx)
    echo "depends=\"${abi:-nginx >= $ep:$v, nginx < $ep:$v.999}, glibc >= $glibc\""
  fi ;;
esac
PROBE

ruid=""
for spec in "$@"; do
  arch=amd64; case "$spec" in *@*) arch=${spec#*@}; spec=${spec%@*} ;; esac
  kind=${spec%%/*}; target=${spec#*/}
  out="$REL_WORK/modules/$s/$kind/${target}_$arch"
  if [ "${FORCE:-0}" != 1 ] && [ -s "$out/BUILDINFO" ]; then log "$spec@$arch: already built"; continue; fi
  rm -rf "$out"; mkdir -p "$out"
  log "$spec@$arch at $s"
  case "$kind/$target/$arch" in
  apache/freebsd/amd64)
    r=/root/inx-release
    remote_src ssh_ "$FREEBSD_HOST" "$r" "$s" "$src"
    ssh_ "$FREEBSD_HOST" "pkg info -e apache24 || pkg install -y apache24 >/dev/null
      cd $r/src/$s/imagenext && CARGO_TARGET_DIR=$r/target-apache CARGO_BUILD_JOBS=$FREEBSD_JOBS modules/apache/build.sh >&2 &&
      strip --strip-debug modules/apache/mod_imagenext.so"
    ssh_ "$FREEBSD_HOST" "cat $r/src/$s/imagenext/modules/apache/mod_imagenext.so" > "$out/mod_imagenext.so"
    {
      echo "format=freebsd"; echo "repo=$(ssh_ "$FREEBSD_HOST" 'pkg config abi')"
      v=$(ssh_ "$FREEBSD_HOST" "pkg query '%v' apache24")
      echo "webserver=apache24-$v"; echo "depends_origin=www/apache24"; echo "depends_version=$v"
    } > "$out/BUILDINFO"
    ;;
  nginx/freebsd/amd64)
    # Packaged as an archive per nginx version (package-module.sh): the pkg repository's nginx (quarterly).
    r=/root/inx-release
    remote_src ssh_ "$FREEBSD_HOST" "$r" "$s" "$src"
    ssh_ "$FREEBSD_HOST" "cd $r/src/$s/imagenext && CARGO_TARGET_DIR=$r/target-nginx CARGO_BUILD_JOBS=$FREEBSD_JOBS \
      modules/nginx/build-freebsd.sh $r/mod/$s/nginx >&2"
    ssh_ "$FREEBSD_HOST" "cat $r/mod/$s/nginx/ngx_http_imagenext_module.so" > "$out/ngx_http_imagenext_module.so"
    ssh_ "$FREEBSD_HOST" "cat $r/mod/$s/nginx/BUILDINFO" > "$out/BUILDINFO.nginx"
    {
      echo "format=freebsd"; echo "repo=$(ssh_ "$FREEBSD_HOST" 'pkg config abi')"
      echo "webserver=nginx-$(ssh_ "$FREEBSD_HOST" "nginx -v 2>&1 | sed -n 's|.*nginx/\([0-9.]*\).*|\1|p'")"
    } > "$out/BUILDINFO"
    ;;
  apache/*/arm64)
    w="$REL_WORK/apache-arm64/$s"; mkdir -p "$w"
    [ -d "$w/imagenext" ] || tar -xzf "$src" -C "$w"
    printf '%s\n' "$probe" > "$out/probe.sh"
    docker run --rm --cpus "$ARM64_CPUS" -e CARGO_BUILD_JOBS="$ARM64_CPUS" -e KIND=apache -e SO=/out/mod_imagenext.so \
      -v "$w:/src:ro" -v "$out:/out" -v "inx-cargo-registry-module-$target:/usr/local/cargo/registry" \
      "imagenext-build/module-$target" sh -c '
        set -e; cp -a /src/imagenext /build; cd /build
        modules/apache/build.sh >&2
        cp modules/apache/mod_imagenext.so /out/ && strip --strip-debug /out/mod_imagenext.so
        sh /out/probe.sh > /out/BUILDINFO'
    rm -f "$out/probe.sh"
    ;;
  apache/*/amd64)
    r='~/inx-release'; ruid=$(ssh_ "$AMD64_HOST" 'echo $(id -u):$(id -g)')
    ssh_ "$AMD64_HOST" "mkdir -p $r/src $r/mod/$s/$kind/$target"
    remote_src ssh_ "$AMD64_HOST" "$r" "$s" "$src"
    printf '%s\n' "$probe" | ssh_ "$AMD64_HOST" "cat > $r/mod/$s/$kind/$target/probe.sh"
    ssh_ "$AMD64_HOST" "cd $r && docker run --rm --cpuset-cpus 0-$((AMD64_CPUS - 1)) -e CARGO_BUILD_JOBS=$AMD64_CPUS -e KIND=apache \
      -e SO=/out/mod_imagenext.so -v \$PWD/src/$s:/src:ro -v \$PWD/mod/$s/$kind/$target:/out \
      -v inx-cargo-registry-module-$target:/usr/local/cargo/registry imagenext-build/module-$target sh -c '
        set -e; cp -a /src/imagenext /build; cd /build
        modules/apache/build.sh >&2
        cp modules/apache/mod_imagenext.so /out/ && strip --strip-debug /out/mod_imagenext.so
        sh /out/probe.sh > /out/BUILDINFO; chown -R $ruid /out'"
    for f in mod_imagenext.so BUILDINFO; do ssh_ "$AMD64_HOST" "cat $r/mod/$s/$kind/$target/$f" > "$out/$f"; done
    ;;
  nginx/*/amd64 | nginx/*/arm64)
    # build-in-container.sh as modules/nginx/build.sh runs it, plus a CPU limit ($AMD64_CPUS) and the dependency probe.
    run='set -e; sh /in/modules/nginx/build-in-container.sh >&2; SO=/out/ngx_http_imagenext_module.so KIND=nginx sh /out/probe.sh > /out/BUILDINFO.pkg'
    case $target in
    debian-bookworm) image=debian:bookworm ;; debian-trixie) image=debian:trixie ;;
    ubuntu-jammy) image=ubuntu:22.04 ;; ubuntu-noble) image=ubuntu:24.04 ;;
    almalinux-8) image=almalinux:8 ;; almalinux-9) image=almalinux:9 ;;
    almalinux-10) image=almalinux:10 ;; amazonlinux-2023) image=amazonlinux:2023 ;;
    *) die "unknown nginx target $target" ;;
    esac
    if [ "$arch" = amd64 ]; then
      r='~/inx-release'; ruid=$(ssh_ "$AMD64_HOST" 'echo $(id -u):$(id -g)')
      ssh_ "$AMD64_HOST" "mkdir -p $r/src $r/mod/$s/$kind/$target"
      remote_src ssh_ "$AMD64_HOST" "$r" "$s" "$src"
      printf '%s\n' "$probe" | ssh_ "$AMD64_HOST" "cat > $r/mod/$s/$kind/$target/probe.sh"
      ssh_ "$AMD64_HOST" "cd $r && R=\$PWD/src/$s/imagenext && docker run --rm --cpuset-cpus 0-$((AMD64_CPUS - 1)) -e TARGET=$target -e NGINX_VERSION= \
        -v \$R/modules/nginx:/in/modules/nginx:ro -v \$R/crates/imagenext-core:/in/crates/imagenext-core:ro \
        -v \$R/Cargo.toml:/in/Cargo.toml:ro -v \$PWD/mod/$s/$kind/$target:/out -v imagenext-nginx-cargo-$target:/root/.cargo \
        $image sh -c '$run; chown -R $ruid /out' && cat mod/$s/$kind/$target/BUILDINFO.pkg"
      for f in ngx_http_imagenext_module.so BUILDINFO BUILDINFO.pkg; do ssh_ "$AMD64_HOST" "cat $r/mod/$s/$kind/$target/$f" > "$out/$f"; done
    else
      w="$REL_WORK/nginx-arm64/$s"; mkdir -p "$w"
      [ -d "$w/imagenext" ] || tar -xzf "$src" -C "$w"
      printf '%s\n' "$probe" > "$out/probe.sh"
      docker run --rm --cpus "$ARM64_CPUS" -e TARGET="$target" -e NGINX_VERSION= \
        -v "$w/imagenext/modules/nginx:/in/modules/nginx:ro" -v "$w/imagenext/crates/imagenext-core:/in/crates/imagenext-core:ro" \
        -v "$w/imagenext/Cargo.toml:/in/Cargo.toml:ro" -v "$out:/out" -v "imagenext-nginx-cargo-$target:/root/.cargo" \
        "$image" sh -c "$run"
      rm -f "$out/probe.sh"
    fi
    # keep the build's own BUILDINFO as BUILDINFO.nginx; BUILDINFO is the shell fragment
    mv "$out/BUILDINFO" "$out/BUILDINFO.nginx"; mv "$out/BUILDINFO.pkg" "$out/BUILDINFO"
    ;;
  *) die "cannot build $kind/$target for $arch" ;;
  esac
  echo "arch=$arch" >> "$out/BUILDINFO"
  log "$spec@$arch: $(tr '\n' ' ' < "$out/BUILDINFO")"
done
