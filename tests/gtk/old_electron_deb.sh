#!/bin/sh
# Builds a stand-in for the Electron package that was called `keyshoal`
# before 0.3.0 (PR #3), to test the upgrade to the GTK package. It has the
# same AppArmor profile as a conffile and the same maintainer scripts that
# scripts/package-deb.mjs wrote then, with a dummy app in /opt/keyshoal.
#   tests/gtk/old_electron_deb.sh OUT_DIR   ->  OUT_DIR/keyshoal_0.1.0_ARCH.deb
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
out=$1
arch=$(dpkg --print-architecture)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
umask 022
pkg=$stage/pkg
mkdir -p "$pkg/DEBIAN" "$pkg/opt/keyshoal/chrome/extension" "$pkg/etc/apparmor.d" \
  "$pkg/usr/bin" "$pkg/usr/share/applications"
printf '#!/bin/sh\necho old keyshoal\n' > "$pkg/opt/keyshoal/keyshoal"
chmod 0755 "$pkg/opt/keyshoal/keyshoal"
cp "$root/extension/manifest.json" "$pkg/opt/keyshoal/chrome/extension/"
ln -s /opt/keyshoal/keyshoal "$pkg/usr/bin/keyshoal"
printf '[Desktop Entry]\nType=Application\nName=Keyshoal\nExec=/opt/keyshoal/keyshoal\n' \
  > "$pkg/usr/share/applications/keyshoal.desktop"
cp "$root/docs/keyshoal.apparmor" "$pkg/etc/apparmor.d/keyshoal"
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: keyshoal
Version: 0.1.0
Architecture: $arch
Maintainer: Keyshoal <keyshoal@keyshoal.invalid>
Description: Stand-in for the Electron keyshoal 0.1.0 package (upgrade test)
CONTROL
echo /etc/apparmor.d/keyshoal > "$pkg/DEBIAN/conffiles"
cat > "$pkg/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = configure ] && aa-enabled --quiet 2>/dev/null; then
  apparmor_parser -r -T -W /etc/apparmor.d/keyshoal || true
fi
SCRIPT
cat > "$pkg/DEBIAN/prerm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = remove ] && aa-enabled --quiet 2>/dev/null; then
  apparmor_parser -R /etc/apparmor.d/keyshoal 2>/dev/null || true
fi
SCRIPT
cat > "$pkg/DEBIAN/postrm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = purge ]; then
  rm -f /etc/apparmor.d/cache/keyshoal /var/cache/apparmor/*/keyshoal
fi
SCRIPT
chmod 0755 "$pkg/DEBIAN/postinst" "$pkg/DEBIAN/prerm" "$pkg/DEBIAN/postrm"
mkdir -p "$out"
dpkg-deb --root-owner-group --build "$pkg" "$out/keyshoal_0.1.0_${arch}.deb" >/dev/null
echo "$out/keyshoal_0.1.0_${arch}.deb"
