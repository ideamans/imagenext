#!/bin/sh
# Runs inside a distribution's container (see linux.sh): installs that distribution's Apache, nginx and PHP,
# builds the Apache and nginx modules against them, then runs the integration scenarios against every form.
#
#   /src    the repository (read-only)          /bins   imagenext-{batch,watch,server,convert} (static, read-only)
#   /results  results and logs of failures       /cache  Rust toolchain, crate registry, Apache module target
#
# Environment: DISTRO (debian12 ...), FORMS (default auto), RECORDS (default auto,off,broken), SCENARIO (glob).
set -eu
log() { printf '\n== %s (%ss)\n' "$*" "$(($(date +%s) - T0))" >&2; }
T0=$(date +%s)
. /etc/os-release

# 1. The distribution's web servers, PHP, Python >= 3.11, and what the modules' builds need.
log "packages ($PRETTY_NAME, $(uname -m))"
case $ID in
debian|ubuntu)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    py=python3
    [ "$VERSION_ID" = 22.04 ] && py=python3.11
    apt-get install -y -qq --no-install-recommends ca-certificates curl gcc make libc6-dev file \
        apache2 apache2-dev nginx php-fpm php-cli libapache2-mod-php $py >/dev/null
    PY=$(command -v $py) ;;
almalinux|amzn)
    case $ID/$VERSION_ID in
        almalinux/8*) py=python3.11; modphp='php php-json'; rpmcfg=redhat-rpm-config
            # EL8 defaults to PHP 7.2, below what imagenext.php supports: 7.4, the oldest supported (json is a package)
            dnf module enable -y -q php:7.4 >/dev/null ;;
        almalinux/9*) py=python3.11; modphp=; rpmcfg=redhat-rpm-config ;;
        almalinux/10*) py=python3; modphp=; rpmcfg=redhat-rpm-config ;;
        amzn/*) py=python3.11; modphp=; rpmcfg= ;;
    esac
    # redhat-rpm-config: apxs compiles with its specs (redhat-hardened-ld), a weak dependency of httpd-devel
    dnf install -y -q --setopt=install_weak_deps=False ca-certificates gcc make file tar gzip findutils procps-ng \
        httpd httpd-devel nginx php-fpm php-cli $modphp $rpmcfg $py >/dev/null
    PY=$(command -v $py) ;;
*) echo "unsupported distribution $ID" >&2; exit 2 ;;
esac
$PY --version

# 2. Rust, shared by both module builds (the nginx build script expects it in /root/.cargo).
mkdir -p /cache/cargo
[ -e /root/.cargo ] || ln -s /cache/cargo /root/.cargo
export CARGO_HOME=/root/.cargo RUSTUP_HOME=/root/.cargo/rustup PATH=/root/.cargo/bin:$PATH
if ! cargo --version >/dev/null 2>&1; then
    log "rust"
    curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --no-modify-path --profile minimal --default-toolchain 1.93.0
fi

# 3. A copy of the source (the module builds write into it), without targets and codec submodules.
mkdir -p /work/src
tar -C /src --exclude=./target --exclude=./docs --exclude=./crates/imagenext-codec/deps -cf - . | tar -C /work/src -xf -

# 4. The programs where the packages put them: the modules start their bundled converter from a fixed path.
for k in apache nginx; do install -D -m 0755 /bins/imagenext-convert /usr/libexec/imagenext/$k/imagenext-convert; done

log "Apache module ($(apachectl -v 2>/dev/null | head -1 || httpd -v | head -1))"
CARGO_TARGET_DIR=/cache/target-apache sh /work/src/modules/apache/build.sh >/work/apache-build.log 2>&1 \
    || { tail -40 /work/apache-build.log; exit 1; }
APACHE_MODULE=/work/src/modules/apache/mod_imagenext.so

log "nginx module ($(nginx -v 2>&1))"
case $DISTRO in
    debian12) nt=debian-bookworm ;; debian13) nt=debian-trixie ;; ubuntu2204) nt=ubuntu-jammy ;;
    ubuntu2404) nt=ubuntu-noble ;; alma8) nt=almalinux-8 ;; alma9) nt=almalinux-9 ;; alma10) nt=almalinux-10 ;;
    al2023) nt=amazonlinux-2023 ;; *) echo "unknown DISTRO $DISTRO" >&2; exit 2 ;;
esac
# the release build script, as modules/nginx/build.sh runs it: inputs in /in, the module in /out
mkdir -p /in/modules /in/crates /out
ln -sfn /work/src/modules/nginx /in/modules/nginx
ln -sfn /work/src/crates/imagenext-core /in/crates/imagenext-core
ln -sfn /work/src/Cargo.toml /in/Cargo.toml
TARGET=$nt NGINX_VERSION= sh /work/src/modules/nginx/build-in-container.sh >/work/nginx-build.log 2>&1 \
    || { tail -60 /work/nginx-build.log; exit 1; }
NGINX_MODULE=/out/ngx_http_imagenext_module.so

# 5. The scenarios.
log "integration scenarios"
set +e
$PY /work/src/tests/integration/run.py --bins /bins --apache-module "$APACHE_MODULE" --nginx-module "$NGINX_MODULE" \
    --forms "${FORMS:-auto}" --records "${RECORDS:-auto,off,broken}" --scenario "${SCENARIO:-*}" \
    --work /work/it --json "/results/results-$DISTRO.json"
rc=$?
log "done (exit $rc)"
[ $rc -eq 0 ] || tar -C /work -czf "/results/it-work-$DISTRO.tar.gz" it 2>/dev/null
exit $rc
