# image/next: after an erase, load the best remaining copy of the SELinux policy module, or remove the module when
# no package ships it any more (rpm %postun; see rpm-post.sh).
if [ "$1" = 0 ] && command -v semodule >/dev/null 2>&1; then
  inx_cil=$(for f in /usr/share/selinux/packages/imagenext/*/imagenext.cil; do
    [ -e "$f" ] && printf '%s %s\n' "$(sed -n 's/^;; policy version //p' "$f" | head -n1)" "$f"
  done | sort -V | tail -n1 | cut -d' ' -f2-)
  if [ -n "$inx_cil" ]; then
    semodule -i "$inx_cil" >/dev/null 2>&1 || :
  elif semodule -l 2>/dev/null | grep -qx imagenext; then
    semodule -r imagenext >/dev/null 2>&1 || :
  fi
fi
