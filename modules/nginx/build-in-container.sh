#!/bin/sh
# Runs inside the distribution's container (see build.sh). Inputs under /in (read-only),
# output to /out, Rust and the crate cache in /root/.cargo (a docker volume per target).
set -eu

log() { printf '== %s\n' "$*" >&2; }

# 1. The distribution's nginx and the build dependencies.
case $TARGET in
    debian-bookworm|debian-trixie|ubuntu-jammy|ubuntu-noble|nginx-stable|nginx-mainline)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends curl ca-certificates gnupg build-essential \
            libpcre2-dev zlib1g-dev libssl-dev clang libclang-dev pkg-config >/dev/null
        case $TARGET in
            nginx-stable|nginx-mainline)
                branch=${TARGET#nginx-}; sub=; [ "$branch" = mainline ] && sub=/mainline
                curl -fsSL https://nginx.org/keys/nginx_signing.key | gpg --dearmor > /usr/share/keyrings/nginx.gpg
                . /etc/os-release
                echo "deb [signed-by=/usr/share/keyrings/nginx.gpg] https://nginx.org/packages$sub/debian $VERSION_CODENAME nginx" \
                    > /etc/apt/sources.list.d/nginx.list
                apt-get update -qq ;;
        esac
        apt-get install -y -qq --no-install-recommends nginx >/dev/null
        # nginx before 1.21.5 (Ubuntu 22.04) and some builds after it link the old PCRE (libpcre3)
        # (Debian 13 still names it, without an installation candidate)
        if apt-cache policy libpcre3-dev 2>/dev/null | grep -q 'Candidate: [0-9]'; then
            apt-get install -y -qq --no-install-recommends libpcre3-dev >/dev/null
        fi ;;
    almalinux-8|almalinux-9|almalinux-10|amazonlinux-2023)
        case $TARGET in
            # clang-devel and some -devel packages live in CodeReady Builder ("powertools" on EL8)
            almalinux-8) dnf install -y -q dnf-plugins-core >/dev/null && dnf config-manager --set-enabled powertools ;;
            almalinux-9|almalinux-10) dnf install -y -q dnf-plugins-core >/dev/null && dnf config-manager --set-enabled crb ;;
        esac
        dnf install -y -q --setopt=install_weak_deps=False nginx gcc make tar gzip findutils \
            pcre2-devel zlib-devel openssl-devel clang clang-devel which >/dev/null
        # the old PCRE, for nginx linked against it (EL8, EL9); gone from EL10
        dnf install -y -q pcre-devel >/dev/null 2>&1 || true ;;
esac

version=${NGINX_VERSION:-$(nginx -v 2>&1 | sed -n 's|.*nginx/\([0-9.]*\).*|\1|p')}
log "nginx $version ($TARGET, $(uname -m))"

# 2. Rust (toolchain and crate cache kept in the volume mounted at /root/.cargo).
export CARGO_HOME=/root/.cargo RUSTUP_HOME=/root/.cargo/rustup PATH=/root/.cargo/bin:$PATH
if ! cargo --version >/dev/null 2>&1; then
    log "installing Rust"
    curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --no-modify-path --profile minimal --default-toolchain 1.93.0
fi

# 3. nginx source of exactly that version.
mkdir -p /build && cd /build
curl -fsSL "https://nginx.org/download/nginx-$version.tar.gz" -o nginx.tar.gz
tar xzf nginx.tar.gz
src=/build/nginx-$version

# The module and imagenext-core, with a root manifest holding only what the core inherits.
mkdir -p /build/repo/modules /build/repo/crates
cp -a /in/modules/nginx /build/repo/modules/nginx
cp -a /in/crates/imagenext-core /build/repo/crates/imagenext-core
sed -n '/^\[workspace.package\]/,$p' /in/Cargo.toml > /build/repo/ws.toml
{ printf '[workspace]\nresolver = "2"\nmembers = ["crates/imagenext-core"]\nexclude = ["modules/nginx"]\n\n'; cat /build/repo/ws.toml; } \
    > /build/repo/Cargo.toml
rm -f /build/repo/ws.toml

# 4. Configure with the package's arguments, minus its dynamic modules (they need libraries
# we do not install and do not change the binary interface: --with-compat covers it) and minus
# the compiler options (distribution-specific specs files); nginx adds -fPIC for modules.
args=$(nginx -V 2>&1 | sed -n 's/^configure arguments: //p')
eval "set -- $args"
keep=
for a in "$@"; do
    case $a in
        --with-*=dynamic|--add-dynamic-module=*|--add-module=*|--with-cc-opt=*|--with-ld-opt=*) ;;
        --with-compat|--with-debug|--with-threads|--with-file-aio) keep="$keep '$a'" ;;
        --with-http_*|--with-pcre*|--with-stream*|--with-mail*|--with-poll_module|--with-select_module) keep="$keep '$a'" ;;
        --prefix=*|--sbin-path=*|--modules-path=*|--conf-path=*|--error-log-path=*|--http-log-path=*|--pid-path=*|--lock-path=*|--http-*-temp-path=*|--user=*|--group=*) keep="$keep '$a'" ;;
        *) ;;
    esac
done
# --with-compat only when the distribution's nginx has it: it is part of the module signature that nginx checks when
# it loads a module, so a module built with it does not load into an nginx built without it (EL8's 1.14).
compat=
case " $args " in
    *" --with-compat "*) compat=--with-compat ;;
    *) log "nginx $version on $TARGET is not built --with-compat: building with exactly its configure flags" ;;
esac
cd "$src"
# Build against the same PCRE as the distribution's nginx: nginx >= 1.21.5 prefers PCRE2 when both are installed.
if ldd "$(command -v nginx)" 2>/dev/null | grep -q 'libpcre\.so' && grep -q -- '--without-pcre2' auto/options; then
    keep="$keep '--without-pcre2'"
fi
log "./configure $keep $compat --add-dynamic-module=/build/repo/modules/nginx"
eval "./configure $keep $compat --with-cc-opt='-O2 -g' --add-dynamic-module=/build/repo/modules/nginx" > /build/configure.log 2>&1 \
    || { tail -30 /build/configure.log; exit 1; }
log "make modules"
make -j"$(nproc)" modules > /build/make.log 2>&1 || { tail -60 /build/make.log; exit 1; }

cp objs/ngx_http_imagenext_module.so /out/
strip --strip-debug /out/ngx_http_imagenext_module.so

# 5. The distribution's nginx must load it (same version and module signature), or the package would break nginx.
mkdir -p /tmp/ngxt
cat > /tmp/ngxt/nginx.conf <<CONF
load_module /out/ngx_http_imagenext_module.so;
pid /tmp/ngxt/nginx.pid;
error_log /tmp/ngxt/error.log;
events {}
http {}
CONF
if ! nginx -t -c /tmp/ngxt/nginx.conf -p /tmp/ngxt >/tmp/ngxt/t.log 2>&1; then
    cat /tmp/ngxt/t.log >&2
    echo "the distribution's nginx $version does not load the module" >&2
    exit 1
fi
log "nginx -t loads it: $(grep -c successful /tmp/ngxt/t.log) ok"
{
    echo "target: $TARGET"
    echo "arch: $(uname -m)"
    echo "nginx: $version"
    echo "configure: $keep $compat"
    echo "package nginx -V:"
    nginx -V 2>&1 | sed 's/^/  /'
} > /out/BUILDINFO
log "done: /out/ngx_http_imagenext_module.so ($(du -h /out/ngx_http_imagenext_module.so | cut -f1))"
