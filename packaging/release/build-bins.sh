#!/usr/bin/env bash
# Build release binaries of crates for one platform from the source tarball of a revision.
#   build-bins.sh <platform> <rev> <crate>...
#   platform: linux_amd64 (docker on $AMD64_HOST) | linux_arm64 (docker here, colima) | freebsd_amd64 ($FREEBSD_HOST)
#             | windows_amd64 ($WINDOWS_HOST, MSVC) | darwin_arm64 (this Mac, native)
# Output: $REL_WORK/bin/<commit12>/<platform>/<crate>[.exe], stripped. A crate already built for that commit is skipped
# (FORCE=1 rebuilds). Linux binaries are static (musl, imagenext-build/static-musl).
set -euo pipefail
. "$(dirname "$0")/common.sh"
platform=${1:?usage: build-bins.sh <platform> <rev> <crate>...}
rev=$(rev_id "${2:?usage: build-bins.sh <platform> <rev> <crate>...}")
shift 2
[ $# -gt 0 ] || die "no crate given"
s=$(short "$rev")
out="$REL_WORK/bin/$s/$platform"
mkdir -p "$out"
todo=()
for c in "$@"; do
  if [ "${FORCE:-0}" = 1 ] || [ ! -s "$out/$(exe_name "$platform" "$c")" ]; then todo+=("$c"); fi
done
[ ${#todo[@]} -gt 0 ] || { log "$platform: already built: $*"; exit 0; }
src=$("$RELEASE_DIR/src.sh" "$rev")
pargs=""; for c in "${todo[@]}"; do pargs="$pargs -p $c"; done
log "$platform: building ${todo[*]} at $s"

# Script run inside the musl builder: /src (extracted tarball), /work (target dir and cargo home), /out.
musl_script='set -e
export CARGO_HOME=/work/cargo-home CARGO_TARGET_DIR=/work/target
cd /src/imagenext
cargo build --release --locked -j "$JOBS" '"$pargs"'
for c in '"${todo[*]}"'; do cp "/work/target/release/$c" /out/; strip "/out/$c"; file "/out/$c"; done'

case "$platform" in
linux_arm64)
  w="$REL_WORK/musl-arm64"; mkdir -p "$w/work" "$w/src"
  [ -d "$w/src/$s" ] || { mkdir -p "$w/src/$s.tmp" && tar -xzf "$src" -C "$w/src/$s.tmp" && mv "$w/src/$s.tmp" "$w/src/$s"; }
  docker run --rm --cpus "$ARM64_CPUS" --user "$(id -u):$(id -g)" -e JOBS="$ARM64_CPUS" \
    -v "$w/src/$s:/src:ro" -v "$w/work:/work" -v "$out:/out" "$MUSL_IMAGE" sh -c "$musl_script"
  ;;
linux_amd64)
  r='~/inx-release'
  ssh_ "$AMD64_HOST" "mkdir -p $r/src $r/work $r/out/$s"
  remote_src ssh_ "$AMD64_HOST" "$r" "$s" "$src"
  printf '%s\n' "$musl_script" | ssh_ "$AMD64_HOST" "cat > $r/out/$s/build.sh"
  ssh_ "$AMD64_HOST" "cd $r && docker run --rm --cpus $AMD64_CPUS --user \$(id -u):\$(id -g) -e JOBS=$AMD64_CPUS \
    -v \$PWD/src/$s:/src:ro -v \$PWD/work:/work -v \$PWD/out/$s:/out $MUSL_IMAGE sh /out/build.sh"
  for c in "${todo[@]}"; do ssh_ "$AMD64_HOST" "cat $r/out/$s/$c" > "$out/$c.tmp" && mv "$out/$c.tmp" "$out/$c"; done
  ;;
freebsd_amd64)
  r=/root/inx-release
  ssh_ "$FREEBSD_HOST" "mkdir -p $r/src $r/out/$s"
  remote_src ssh_ "$FREEBSD_HOST" "$r" "$s" "$src"
  ssh_ "$FREEBSD_HOST" "cd $r/src/$s/imagenext && CARGO_TARGET_DIR=$r/target cargo build --release --locked -j $FREEBSD_JOBS $pargs &&
    for c in ${todo[*]}; do cp $r/target/release/\$c $r/out/$s/ && strip $r/out/$s/\$c && file $r/out/$s/\$c; done"
  for c in "${todo[@]}"; do ssh_ "$FREEBSD_HOST" "cat $r/out/$s/$c" > "$out/$c.tmp" && mv "$out/$c.tmp" "$out/$c"; done
  ;;
windows_amd64)
  # cmd.exe on the far side. The tarball is unpacked with the bsdtar shipped with Windows (tar.exe).
  r='C:\inx-release'
  ssh_win "if not exist $r\\src\\$s\\imagenext\\Cargo.toml (mkdir $r\\src\\$s 2>nul & tar -xzf - -C $r\\src\\$s)" < "$src"
  # MSVC's environment first: with Strawberry Perl on PATH, CMake would otherwise pick its MinGW gcc.
  vs=$(ssh_win '"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath' | tr -d '\r')
  [ -n "$vs" ] || die "windows: no Visual Studio (Build Tools) found"
  ssh_win "call \"$vs\\VC\\Auxiliary\\Build\\vcvars64.bat\" >nul && set PATH=%USERPROFILE%\\.cargo\\bin;%PATH% && cd /d $r\\src\\$s\\imagenext && set CARGO_TARGET_DIR=$r\\target&& cargo build --release --locked $pargs"
  for c in "${todo[@]}"; do ssh_win "type $r\\target\\release\\$c.exe" > "$out/$c.exe.tmp" && mv "$out/$c.exe.tmp" "$out/$c.exe"; done
  file "$out"/*.exe
  ;;
darwin_arm64)
  w="$REL_WORK/darwin-arm64"; mkdir -p "$w/src"
  [ -d "$w/src/$s" ] || { mkdir -p "$w/src/$s.tmp" && tar -xzf "$src" -C "$w/src/$s.tmp" && mv "$w/src/$s.tmp" "$w/src/$s"; }
  # shellcheck disable=SC2086
  (cd "$w/src/$s/imagenext" && CARGO_TARGET_DIR="$w/target" cargo build --release --locked -j "$ARM64_CPUS" $pargs)
  for c in "${todo[@]}"; do cp "$w/target/release/$c" "$out/"; strip "$out/$c"; file "$out/$c"; done
  ;;
*) die "unknown platform $platform (one of: $ALL_PLATFORMS)" ;;
esac
ls -l "$out"
