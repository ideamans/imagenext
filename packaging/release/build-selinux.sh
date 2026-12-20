#!/usr/bin/env bash
# Build the SELinux policy module of a revision for the RHEL-compatible packages (mod_imagenext,
# nginx-module-imagenext, imagenext-server).
#   build-selinux.sh [rev]
#
# packaging/files/selinux/imagenext.{te,fc} is compiled with selinux-policy-devel in the AlmaLinux 10 module builder
# (imagenext-build/module-alma10 on $AMD64_HOST), converted to CIL and joined with imagenext-port.cil and a ';; policy version' line (portcon cannot
# be written in a .te module). CIL is shipped rather than a .pp so that one file loads on every EL release the
# packages go to (semodule -i accepts CIL). Output: $REL_WORK/selinux/<commit12>/imagenext.cil
set -euo pipefail
. "$(dirname "$0")/common.sh"
rev=$(rev_id "${1:-HEAD}")
s=$(short "$rev")
out="$REL_WORK/selinux/$s"
mkdir -p "$out"
r="~/inx-release/selinux/$s"
ssh_ "$AMD64_HOST" "rm -rf $r && mkdir -p $r"
git -C "$REPO_DIR" archive "$rev" packaging/files/selinux | ssh_ "$AMD64_HOST" "tar -xf - -C $r --strip-components 3"
ruid=$(ssh_ "$AMD64_HOST" 'echo $(id -u):$(id -g)')
# The version rpm-post.sh compares when several packages ship a copy (policy_module(imagenext, <version>)).
pv=$(git -C "$REPO_DIR" show "$rev:packaging/files/selinux/imagenext.te" | sed -n 's/^policy_module(imagenext, *\([0-9.]*\)).*/\1/p')
[ -n "$pv" ] || die "no policy_module version in imagenext.te"
ssh_ "$AMD64_HOST" "cd $r && docker run --rm --cpuset-cpus 0-$((AMD64_CPUS - 1)) -v \$PWD:/w -w /w imagenext-build/module-alma10 sh -c '
  set -e
  rpm -q selinux-policy-devel >/dev/null 2>&1 || dnf install -y -q selinux-policy-devel >/dev/null
  make -s -f /usr/share/selinux/devel/Makefile imagenext.pp >&2
  /usr/libexec/selinux/hll/pp imagenext.pp > imagenext.module.cil
  { echo \";; image/next SELinux policy (packaging/files/selinux/), built from $s\"; echo \";; policy version $pv\"; cat imagenext.module.cil imagenext-port.cil; } > imagenext.cil
  chown -R $ruid /w'"
ssh_ "$AMD64_HOST" "cat $r/imagenext.cil" > "$out/imagenext.cil"
log "$out/imagenext.cil ($(wc -l < "$out/imagenext.cil") lines)"
