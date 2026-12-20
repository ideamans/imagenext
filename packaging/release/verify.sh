#!/usr/bin/env bash
# Install published packages on clean containers with the manual's commands (docs/en/guide/install.md), signatures
# on, and check where the files went. Runs on a docker host: the amd64 build host, this Mac (colima) for arm64.
#   ssh "$AMD64_HOST" 'bash -s -- imagenext-batch imagenext-watch' < verify.sh
#   bash verify.sh imagenext-batch imagenext-watch                     # here: arm64
# ONLY="trixie el10" limits the distributions. CHECK='<shell>' adds a check run after the install (e.g. for modules).
# PRE='<shell>' runs before the manual (e.g. install the web server). Exit status = number of failed distributions.
set -uo pipefail
[ $# -gt 0 ] || { echo "usage: verify.sh <package>..." >&2; exit 2; }
PKGS="$*"
fail=0
apt_prep='export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq curl ca-certificates sudo bsdutils >/dev/null'
dnf_prep='dnf install -y -q sudo util-linux >/dev/null 2>&1 || yum install -y -q sudo util-linux >/dev/null'

read -r -d '' apt_doc <<'DOC'
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://pkg.imagenext.net/imagenext.asc | sudo tee /etc/apt/keyrings/imagenext.asc > /dev/null
. /etc/os-release
sudo tee /etc/apt/sources.list.d/imagenext.sources > /dev/null <<EOF
Types: deb
URIs: https://pkg.imagenext.net/apt
Suites: ${VERSION_CODENAME}
Components: main
Signed-By: /etc/apt/keyrings/imagenext.asc
EOF
sudo apt update
sudo apt install @PKGS@
DOC
read -r -d '' dnf_doc <<'DOC'
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install @PKGS@
DOC

# What the manual says the packages install (programs, configuration, /var/lib/imagenext, disabled units).
read -r -d '' files_check <<'CHK'
set -e
for p in $PKGS; do
  f=${p#imagenext-}
  case $p in
  imagenext-batch|imagenext-watch|imagenext-server)
    test -x /usr/bin/$p && echo "ok /usr/bin/$p"
    test -f /etc/imagenext/$f.toml && echo "ok /etc/imagenext/$f.toml"
    /usr/bin/$p version
    if [ $p != imagenext-batch ]; then
      test -f /usr/lib/systemd/system/$p.service && echo "ok unit $p.service: $(grep -E '^User=' /usr/lib/systemd/system/$p.service)"
      test ! -e /etc/systemd/system/multi-user.target.wants/$p.service && echo "ok $p.service not enabled"
    fi ;;
  esac
done
test "$(stat -c '%U %a' /var/lib/imagenext)" = "root 755" && echo "ok /var/lib/imagenext root 0755"
if command -v dpkg > /dev/null; then for p in $PKGS; do dpkg-query -W -f='${Package} ${Version} conffiles:${Conffiles}\n' $p | tr '\n' ' '; echo; done
else rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE} %{SIGPGP:pgpsig}%{RSAHEADER:pgpsig}\n' $PKGS; rpm -qc $PKGS; fi
CHK

run() { # name image prep doc
  local name=$1 image=$2 prep=$3 doc=${4//@PKGS@/$PKGS} rc
  if [ -n "${ONLY:-}" ] && [[ " $ONLY " != *" $name "* ]]; then return; fi
  echo "=== $name ($image)"
  docker pull -q "$image" > /dev/null
  # The manual runs in a terminal (script(1)); its questions get "y", one every 3 seconds, as a person would answer.
  docker run --rm -i -e DOC="$doc" -e PKGS="$PKGS" -e CHK="$files_check" -e EXTRA="${CHECK:-}" -e PRE="${PRE:-}" "$image" bash -c "set -e
$prep
eval \"\$PRE\"
printf '%s\\n' \"\$DOC\" > /tmp/doc.sh
echo '--- the manual'
script -qec 'bash -e /tmp/doc.sh' /dev/null
echo '--- checks'
bash -c \"\$CHK\"
[ -z \"\$EXTRA\" ] || bash -ec \"\$EXTRA\"" < <(while sleep 3; do echo y; done) > "/tmp/verify-$name.log" 2>&1
  rc=$?
  sed -n '/^--- checks/,$p' "/tmp/verify-$name.log" | sed 's/^/  /' | tail -n 40
  if [ $rc = 0 ]; then echo "--- $name: OK"; else echo "--- $name: FAILED ($rc, log /tmp/verify-$name.log)"; tail -n 15 "/tmp/verify-$name.log"; fail=$((fail + 1)); fi
}

run bookworm debian:bookworm "$apt_prep" "$apt_doc"
run trixie debian:trixie "$apt_prep" "$apt_doc"
run jammy ubuntu:jammy "$apt_prep" "$apt_doc"
run noble ubuntu:noble "$apt_prep" "$apt_doc"
run el8 almalinux:8 "$dnf_prep" "$dnf_doc"
run el9 almalinux:9 "$dnf_prep" "$dnf_doc"
run el10 almalinux:10 "$dnf_prep" "$dnf_doc"
run al2023 amazonlinux:2023 "$dnf_prep" "$dnf_doc"
echo "failed: $fail"
exit $fail
