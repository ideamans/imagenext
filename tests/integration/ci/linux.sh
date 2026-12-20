#!/bin/sh
# Integration tests in one Linux distribution's container (docker): its own Apache, nginx and PHP, both modules
# built against them, every form run by tests/integration/run.py.
#
#   tests/integration/ci/linux.sh <distro> <bins dir> [<results dir>]
#
#   distro:    debian12 debian13 ubuntu2204 ubuntu2404 alma8 alma9 alma10 al2023
#   bins dir:  static imagenext-batch, -watch, -server, -convert for this architecture (ci/build-static.sh)
#   results:   default target/it-results; results-<distro>.json, and it-work-<distro>.tar.gz after a failure
#
# The architecture is docker's default platform. Environment: FORMS, RECORDS, SCENARIO (passed to run.py),
# INX_IT_CACHE (default target/it-cache/<distro>-<arch>: Rust toolchain, crates, the Apache module's target).
set -eu
distro=${1:?usage: linux.sh <distro> <bins dir> [<results dir>]}
bins=$(cd "${2:?bins dir}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
results=${3:-$repo/target/it-results}
mkdir -p "$results"
results=$(cd "$results" && pwd)
case $distro in
    debian12) image=debian:bookworm ;; debian13) image=debian:trixie ;;
    ubuntu2204) image=ubuntu:22.04 ;; ubuntu2404) image=ubuntu:24.04 ;;
    alma8) image=almalinux:8 ;; alma9) image=almalinux:9 ;; alma10) image=almalinux:10 ;;
    al2023) image=amazonlinux:2023 ;;
    *) echo "linux.sh: unknown distro $distro" >&2; exit 64 ;;
esac
arch=$(docker version --format '{{.Server.Arch}}')
cache=${INX_IT_CACHE:-$repo/target/it-cache/$distro-$arch}
mkdir -p "$cache"
for b in imagenext-batch imagenext-watch imagenext-server imagenext-convert; do
    [ -x "$bins/$b" ] || { echo "linux.sh: $bins/$b is missing" >&2; exit 2; }
done
exec docker run --rm --init -e DISTRO="$distro" -e FORMS="${FORMS:-auto}" -e RECORDS="${RECORDS:-auto,off,broken}" \
    -e SCENARIO="${SCENARIO:-*}" -e INX_IT_JOBS="${INX_IT_JOBS:-}" -e INX_IT_NGINX_LOG="${INX_IT_NGINX_LOG:-}" -e GITHUB_STEP_SUMMARY=/results/summary.md \
    -v "$repo:/src:ro" -v "$bins:/bins:ro" -v "$results:/results" -v "$cache:/cache" \
    "$image" sh /src/tests/integration/ci/in-container.sh
