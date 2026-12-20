# image/next: load the SELinux policy module (rpm %post; imagenext.te). Every package that needs it ships its own copy,
# /usr/share/selinux/packages/imagenext/<package>/imagenext.cil (one shared file would conflict between releases);
# the copy with the highest policy version is loaded.
inx_cil=$(for f in /usr/share/selinux/packages/imagenext/*/imagenext.cil; do
  [ -e "$f" ] && printf '%s %s\n' "$(sed -n 's/^;; policy version //p' "$f" | head -n1)" "$f"
done | sort -V | tail -n1 | cut -d' ' -f2-)
if [ -n "$inx_cil" ] && command -v semodule >/dev/null 2>&1; then
  semodule -i "$inx_cil" >/dev/null 2>&1 || echo "WARNING (image/next): semodule -i $inx_cil failed" >&2
  if command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then restorecon -R /var/lib/imagenext >/dev/null 2>&1 || :; fi
fi
