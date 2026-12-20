#!/usr/bin/env bash
# Check the published site from clean containers: the exact commands of docs/en/guide/install.md (package name
# swapped), with signature checks on, then install.sh. Needs docker on an amd64 host (the amd64 build host):
#   ssh "$AMD64_HOST" 'bash -s' < test/verify.sh                      # imagenext-hello
#   ssh "$AMD64_HOST" 'bash -s -- imagenext-batch "imagenext-batch version"' < test/verify.sh
# ONLY="trixie el10" runs some of them. Exit status is the number of failed checks.
set -uo pipefail
PKG=${1:-imagenext-hello}
RUN=${2:-imagenext-hello}
fail=0

# What a minimal image lacks and a real server has: curl, sudo, CA certificates.
apt_prep='export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq curl ca-certificates sudo bsdutils >/dev/null'
dnf_prep='dnf install -y -q sudo util-linux >/dev/null'

# The manual's blocks, verbatim except the package name.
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
sudo apt install @PKG@
DOC
read -r -d '' dnf_doc <<'DOC'
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install @PKG@
DOC
read -r -d '' script_doc <<'DOC'
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- @PKG@
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- @PKG@ --dir "$HOME/bin"
DOC

run() { # name image prep doc check
  local name=$1 image=$2 prep=$3 doc=${4//@PKG@/$PKG} check=$5 rc
  if [ -n "${ONLY:-}" ] && [[ " $ONLY " != *" $name "* ]]; then return; fi
  echo "=== $name ($image)"
  # The manual's lines run in a terminal (script(1) gives them a pty) and the questions of apt install / dnf install
  # (and dnf's key import) are answered "y" through it, as a person would (one "y" every 3 seconds: a flood of input
  # echoed by the pty never ends). Without a terminal dnf refuses to import
  # the key ("running unattended") unless -y is given.
  docker run --rm -i -e DOC="$doc" "$image" bash -c "set -e
$prep
printf '%s\\n' \"\$DOC\" > /tmp/doc.sh
echo '--- the manual'
script -qec 'bash -e /tmp/doc.sh' /dev/null
echo '--- checks'
$check" < <(while sleep 3; do echo y; done) > "/tmp/verify-$name.log" 2>&1
  rc=$?
  tail -n 12 "/tmp/verify-$name.log" | sed 's/^/  /'
  if [ $rc = 0 ]; then echo "--- $name: OK"; else echo "--- $name: FAILED ($rc, log /tmp/verify-$name.log)"; fail=$((fail + 1)); fi
}

docker pull -q debian:trixie > /dev/null; docker pull -q ubuntu:noble > /dev/null
docker pull -q almalinux:10 > /dev/null; docker pull -q amazonlinux:2023 > /dev/null

apt_check="$RUN
apt-cache policy $PKG | head -4
# negative: with another key in Signed-By, apt must refuse the repository
kr=/usr/share/keyrings/debian-archive-keyring.gpg; [ -f \$kr ] || kr=/usr/share/keyrings/ubuntu-archive-keyring.gpg
sed -i \"s#^Signed-By: .*#Signed-By: \$kr#\" /etc/apt/sources.list.d/imagenext.sources
grep Signed-By /etc/apt/sources.list.d/imagenext.sources
rm -f /var/lib/apt/lists/*imagenext*  # else apt may keep the verified copy (Hit) without checking again
if apt-get update 2>&1 | grep imagenext | grep -E 'NO_PUBKEY|signature verification failed|is not signed|Missing key'; then echo 'wrong key: refused (good)'; else echo 'wrong key: ACCEPTED'; exit 9; fi"
dnf_check="$RUN
rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE} signed: %{SIGPGP:pgpsig}%{RSAHEADER:pgpsig}\n' $PKG
dnf -q repoinfo imagenext 2>/dev/null | grep -E 'Repo-baseurl|Repo-id' || true
grep -E '^(gpgcheck|repo_gpgcheck)=1' /etc/yum.repos.d/imagenext.repo
# negative: with another key, dnf must refuse the repository metadata
key=\$(ls /etc/pki/rpm-gpg/* | head -1)
sed -i \"s#^gpgkey=.*#gpgkey=file://\$key#\" /etc/yum.repos.d/imagenext.repo
rpm -e $PKG >/dev/null 2>&1 || true
rpm -e gpg-pubkey-\$(rpm -q --qf '%{VERSION}\n' gpg-pubkey | while read v; do rpm -qi gpg-pubkey-\$v | grep -q 'image/next' && echo \$v; done) >/dev/null 2>&1 || true
dnf clean all >/dev/null
if dnf -y install $PKG >/dev/null 2>&1; then echo 'wrong key: ACCEPTED'; exit 9; else echo 'wrong key: refused (good)'; fi"

run trixie debian:trixie "$apt_prep" "$apt_doc" "$apt_check"
run noble ubuntu:noble "$apt_prep" "$apt_doc" "$apt_check"
run el10 almalinux:10 "$dnf_prep" "$dnf_doc" "$dnf_check"
run al2023 amazonlinux:2023 "$dnf_prep" "$dnf_doc" "$dnf_check"
# install.sh as root (default /usr/local/bin, then --dir) and as a user (default ~/.local/bin).
# jq is what the test program runs; a real program needs nothing.
run script-root debian:trixie "$apt_prep; apt-get install -y -qq jq >/dev/null" "$script_doc" \
  "ls -l /usr/local/bin/$RUN \$HOME/bin/$RUN; $RUN"
run script-user almalinux:10 "dnf install -y -q jq util-linux >/dev/null; useradd -m u" \
  "su - u -c 'curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- $PKG'" \
  "su - u -c '~/.local/bin/$RUN'"
echo "failed: $fail"
exit $fail
