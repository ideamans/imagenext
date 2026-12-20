#!/bin/sh
# Builds ngx_http_imagenext_module.so for one distribution's nginx, inside a container of that
# distribution (docker). A dynamic module must be built for the exact nginx version it is loaded
# into (`--with-compat` makes the rest of the configure flags irrelevant to the binary interface),
# so this script:
#
#   1. starts the distribution's container and installs its nginx package (to read the version
#      and the configure arguments with `nginx -V`), the build dependencies and Rust;
#   2. downloads that version's source from nginx.org;
#   3. runs ./configure with the package's arguments (minus its own dynamic modules) and
#      --add-dynamic-module=modules/nginx, then `make modules` (which runs cargo through
#      auto/rust and links the Rust static library into the .so);
#   4. copies the .so, with the nginx version, to the output directory.
#
# Usage:
#   modules/nginx/build.sh <target> [<output dir>]       (default output: target/nginx-modules)
#
# Targets:
#   debian-bookworm    Debian 12          (nginx 1.22.x)
#   debian-trixie      Debian 13          (nginx 1.26.x)
#   ubuntu-jammy       Ubuntu 22.04       (nginx 1.18.x)
#   ubuntu-noble       Ubuntu 24.04       (nginx 1.24.x)
#   almalinux-8        AlmaLinux 8 / EL8  (nginx 1.14.x, the default module stream)
#   almalinux-9        AlmaLinux 9 / EL9  (nginx 1.20.x)
#   almalinux-10       AlmaLinux 10       (nginx 1.26.x)
#   amazonlinux-2023   Amazon Linux 2023  (nginx 1.28.x / 1.26.x)
#   nginx-stable       nginx.org packages on Debian trixie (stable)
#   nginx-mainline     nginx.org packages on Debian trixie (mainline)
#
# The architecture is the host's (docker's default platform); set DOCKER_PLATFORM=linux/amd64
# to build for another one. Environment: NGINX_VERSION overrides the version read from the
# package (to build ahead of a distribution update).
#
# Output: <output dir>/<target>/ngx_http_imagenext_module.so and BUILDINFO (nginx -V, the
# version the module requires, the architecture). The package must depend on exactly that
# nginx version (Debian: `nginx-abi-<version>-1` where provided, else `nginx (= <version>-*)`;
# RPM: `nginx(abi) = <version>` / `nginx = 1:<version>`).
set -eu

target=${1:?usage: build.sh <target> [<output dir>]}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out=${2:-$repo/target/nginx-modules}
mkdir -p "$out/$target"
out=$(cd "$out/$target" && pwd)

case $target in
    debian-bookworm)  image=debian:bookworm ;;
    debian-trixie)    image=debian:trixie ;;
    ubuntu-jammy)     image=ubuntu:22.04 ;;
    ubuntu-noble)     image=ubuntu:24.04 ;;
    almalinux-8)      image=almalinux:8 ;;
    almalinux-9)      image=almalinux:9 ;;
    almalinux-10)     image=almalinux:10 ;;
    amazonlinux-2023) image=amazonlinux:2023 ;;
    nginx-stable|nginx-mainline) image=debian:trixie ;;
    *) echo "build.sh: unknown target $target" >&2; exit 64 ;;
esac

platform=${DOCKER_PLATFORM:+--platform $DOCKER_PLATFORM}

# Only what the build needs goes into the container: this module and imagenext-core.
# shellcheck disable=SC2086
exec docker run --rm $platform \
    -e TARGET="$target" -e NGINX_VERSION="${NGINX_VERSION:-}" \
    -v "$repo/modules/nginx:/in/modules/nginx:ro" \
    -v "$repo/crates/imagenext-core:/in/crates/imagenext-core:ro" \
    -v "$repo/Cargo.toml:/in/Cargo.toml:ro" \
    -v "$out:/out" \
    -v "imagenext-nginx-cargo-$target:/root/.cargo" \
    "$image" sh /in/modules/nginx/build-in-container.sh
