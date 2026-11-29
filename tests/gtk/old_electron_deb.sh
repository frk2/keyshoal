#!/bin/sh
# Builds a stand-in for a package of the retired Electron app, to test the
# upgrade to the GTK package. It has the Electron package's AppArmor profile
# as a conffile and the same maintainer scripts, with a dummy app in
# /opt/keyshoal. Electron shipped as two packages:
#   keyshoal 0.1.0           (PR #3, before the GTK app took the name)
#   keyshoal-electron 0.1.0  (renamed when the GTK app landed)
#
#   tests/gtk/old_electron_deb.sh OUT_DIR [keyshoal|keyshoal-electron]
#     ->  OUT_DIR/NAME_0.1.0_ARCH.deb
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
out=$1
name=${2:-keyshoal}
case $name in
  keyshoal) conflicts= ;;
  keyshoal-electron) conflicts='Conflicts: keyshoal' ;;
  *) echo "Unknown package $name" >&2; exit 2 ;;
esac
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
# The profile the Electron package installed (docs/keyshoal.apparmor then).
cat > "$pkg/etc/apparmor.d/keyshoal" <<'PROFILE'
abi <abi/4.0>,
include <tunables/global>

# Installed by the keyshoal .deb as /etc/apparmor.d/keyshoal. It allows only
# the root-owned /opt/keyshoal/keyshoal executable to create the user
# namespaces Chromium's renderer sandbox needs. It does not confine the app or
# change the system-wide restriction for other programs.
profile keyshoal /opt/keyshoal/keyshoal flags=(unconfined) {
  userns,

  include if exists <local/keyshoal>
}
PROFILE
{
  echo "Package: $name"
  echo 'Version: 0.1.0'
  echo "Architecture: $arch"
  echo 'Maintainer: Keyshoal <keyshoal@keyshoal.invalid>'
  [ -z "$conflicts" ] || echo "$conflicts"
  echo "Description: Stand-in for the Electron $name 0.1.0 package (upgrade test)"
} > "$pkg/DEBIAN/control"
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
dpkg-deb --root-owner-group --build "$pkg" "$out/${name}_0.1.0_${arch}.deb" >/dev/null
echo "$out/${name}_0.1.0_${arch}.deb"
