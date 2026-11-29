#!/bin/sh
# Builds keyshoal_VERSION_ARCH.deb: the GTK 4 app on the Rust core, the
# Chrome extension, and the unchanged C native-messaging relay.
#
#   scripts/package-gtk-deb.sh [OUT_DIR]
#
# It builds target/release/keyshoal itself (set KEYSHOAL_SKIP_BUILD=1 to use
# an existing one). Needs cargo, a C compiler, dpkg-deb, and the GTK 4 and
# libadwaita development packages.
#
# Layout:
#   /usr/bin/keyshoal
#   /usr/share/applications/app.keyshoal.Vault.desktop
#   /usr/share/icons/hicolor/{scalable,symbolic}/apps/app.keyshoal.Vault*.svg
#   /usr/lib/keyshoal/chrome/{keyshoal-chrome-host,install-chrome-host.sh,extension/}
#
# No AppArmor profile: there is no Chromium sandbox to enable (maintainer
# scripts only retire the old Electron package's profile). The package
# conflicts with keyshoal-electron, which ships /usr/bin/keyshoal too.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
out=${1:-$root/dist}
cd "$root"

version=$(cargo pkgid -p keyshoal-gtk | sed 's/.*[#@]//')
arch=$(dpkg --print-architecture)
if [ "${KEYSHOAL_SKIP_BUILD:-}" != 1 ]; then
  cargo build --release --locked -p keyshoal-gtk
fi
binary=$root/target/release/keyshoal
[ -x "$binary" ] || { echo "No $binary" >&2; exit 1; }

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
pkg=$stage/keyshoal
umask 022
mkdir -p "$pkg/DEBIAN" "$pkg/usr/bin" "$pkg/usr/share/applications" \
  "$pkg/usr/share/icons/hicolor/scalable/apps" "$pkg/usr/share/icons/hicolor/symbolic/apps" \
  "$pkg/usr/lib/keyshoal/chrome" "$pkg/usr/share/doc/keyshoal"

install -m 0755 -s "$binary" "$pkg/usr/bin/keyshoal"
data=crates/keyshoal-gtk/data
install -m 0644 "$data/app.keyshoal.Vault.desktop" "$pkg/usr/share/applications/"
install -m 0644 "$data/icons/hicolor/scalable/apps/app.keyshoal.Vault.svg" "$pkg/usr/share/icons/hicolor/scalable/apps/"
install -m 0644 "$data/icons/hicolor/symbolic/apps/app.keyshoal.Vault-symbolic.svg" "$pkg/usr/share/icons/hicolor/symbolic/apps/"

# The Chrome companion, as scripts/package.mjs builds it for Electron.
chrome=$pkg/usr/lib/keyshoal/chrome
# The same flags as scripts/build-desktop.mjs.
${CC:-cc} -std=c11 -O2 -Wall -Wextra -Werror -D_GNU_SOURCE -D_FORTIFY_SOURCE=2 -fstack-protector-strong \
  -fPIE -pie -Wl,-z,relro,-z,now -s desktop/chrome-host.c -o "$chrome/keyshoal-chrome-host"
chmod 0755 "$chrome/keyshoal-chrome-host"
install -m 0755 scripts/install-chrome-host.sh "$chrome/install-chrome-host.sh"
mkdir -p "$chrome/extension"
for file in extension/*; do
  install -m 0644 "$file" "$chrome/extension/"
done

cat > "$pkg/usr/share/doc/keyshoal/README" <<'EOF'
Keyshoal for Ubuntu: a local-first password manager.

Chrome autofill: load /usr/lib/keyshoal/chrome/extension as an unpacked
extension in chrome://extensions, then run
  /usr/lib/keyshoal/chrome/install-chrome-host.sh YOUR_EXTENSION_ID
Your vault is in ${XDG_CONFIG_HOME:-~/.config}/keyshoal.
EOF
chmod 0644 "$pkg/usr/share/doc/keyshoal/README"

size=$(du -sk --apparent-size "$pkg" | cut -f1)
# Library dependencies from the symbols the binaries use, plus the GTK and
# libadwaita versions the app targets (Ubuntu 24.04: GTK 4.14, libadwaita 1.5).
# librsvg2-common is gdk-pixbuf's SVG loader: GTK only recommends it, and
# without it the app's SVG icon draws as the missing-image placeholder.
mkdir "$stage/debian"
printf 'Source: keyshoal\n\nPackage: keyshoal\nArchitecture: any\n' > "$stage/debian/control"
shlibs=$(cd "$stage" && dpkg-shlibdeps -O -e"$pkg/usr/bin/keyshoal" -e"$chrome/keyshoal-chrome-host" 2>/dev/null |
  sed -n 's/^shlibs:Depends=//p' | tr ',' '\n' | sed 's/^ *//' | grep -v -e '^libgtk-4-1 ' -e '^libadwaita-1-0 ' |
  paste -sd, - | sed 's/,/, /g')
[ -n "$shlibs" ] || { echo 'dpkg-shlibdeps found no dependencies' >&2; exit 1; }
cat > "$pkg/DEBIAN/control" <<EOF
Package: keyshoal
Version: $version
Section: utils
Priority: optional
Architecture: $arch
Installed-Size: $size
Maintainer: Keyshoal <keyshoal@keyshoal.invalid>
Depends: $shlibs, libgtk-4-1 (>= 4.14), libadwaita-1-0 (>= 1.5), librsvg2-common
Recommends: python3
Conflicts: keyshoal-electron
Replaces: keyshoal-electron
Description: Local-first password manager with peer-to-peer sync
 Keyshoal keeps website logins in an encrypted vault on this computer and
 syncs encrypted changes with your other devices over the local network.
 This is the native GTK 4 app. It includes the Chrome extension and its
 native messaging host under /usr/lib/keyshoal/chrome.
EOF
chmod 0644 "$pkg/DEBIAN/control"

# Before 0.3.0, `keyshoal` was the Electron app (PR #3), with the conffile
# /etc/apparmor.d/keyshoal. On that upgrade, unload its profile and remove
# the file (dpkg would keep an obsolete conffile), and say where the Chrome
# extension went.
cat > "$pkg/DEBIAN/preinst" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = upgrade ] && dpkg --compare-versions "$2" lt 0.3.0~; then
  # Unload the Electron build's profile while its file still exists.
  if [ -e /etc/apparmor.d/keyshoal ] && command -v apparmor_parser >/dev/null 2>&1 &&
     grep -qs '^keyshoal ' /sys/kernel/security/apparmor/profiles; then
    apparmor_parser -R /etc/apparmor.d/keyshoal || true
  fi
fi
dpkg-maintscript-helper rm_conffile /etc/apparmor.d/keyshoal 0.3.0~ -- "$@"
SCRIPT
cat > "$pkg/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
dpkg-maintscript-helper rm_conffile /etc/apparmor.d/keyshoal 0.3.0~ -- "$@"
if [ "$1" = configure ] && [ -n "$2" ] && dpkg --compare-versions "$2" lt 0.3.0~; then
  rm -f /etc/apparmor.d/cache/keyshoal /var/cache/apparmor/*/keyshoal
  cat >&2 <<'MSG'
keyshoal: this is now the native GTK app. The Chrome extension moved from
/opt/keyshoal/chrome to /usr/lib/keyshoal/chrome. In chrome://extensions,
remove the old Keyshoal extension, choose Load unpacked with
/usr/lib/keyshoal/chrome/extension, then run
  /usr/lib/keyshoal/chrome/install-chrome-host.sh NEW_EXTENSION_ID
The new app uses a new vault format: create or join a vault in it.
MSG
fi
SCRIPT
cat > "$pkg/DEBIAN/postrm" <<'SCRIPT'
#!/bin/sh
set -e
dpkg-maintscript-helper rm_conffile /etc/apparmor.d/keyshoal 0.3.0~ -- "$@"
SCRIPT
chmod 0755 "$pkg/DEBIAN/preinst" "$pkg/DEBIAN/postinst" "$pkg/DEBIAN/postrm"

mkdir -p "$out"
deb=$out/keyshoal_${version}_${arch}.deb
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$deb" >/dev/null
echo "$deb"
