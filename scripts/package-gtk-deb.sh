#!/bin/sh
# Builds keyshoal_VERSION_ARCH.deb: the GTK 4 app on the Rust core, the
# Chrome extension, and its native-messaging relay (crates/keyshoal-chrome-host).
#
#   scripts/package-gtk-deb.sh [OUT_DIR]
#
# It builds target/release/keyshoal and target/release/keyshoal-chrome-host
# itself (set KEYSHOAL_SKIP_BUILD=1 to use existing ones). Needs cargo,
# dpkg-deb, and the GTK 4 and libadwaita development packages.
#
# Layout:
#   /usr/bin/keyshoal
#   /usr/share/applications/app.keyshoal.Vault.desktop
#   /usr/share/icons/hicolor/{scalable,symbolic}/apps/app.keyshoal.Vault*.svg
#   /usr/lib/keyshoal/chrome/{keyshoal-chrome-host,extension/}
#   /etc/opt/chrome/native-messaging-hosts/com.keyshoal.desktop.json (and the
#     same file for Chromium and Chrome for Testing): the relay registered for
#     the extension's fixed ID, for every user and Chrome profile
#
# No AppArmor profile: there is no Chromium sandbox to enable. The maintainer
# scripts only retire the profile of the Electron app that came before
# (see "Upgrades from the Electron app" in docs/linux.md). The package
# conflicts with keyshoal-electron, which shipped /usr/bin/keyshoal too.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
out=${1:-$root/dist}
cd "$root"

version=$(cargo pkgid -p keyshoal-gtk | sed 's/.*[#@]//')
arch=$(dpkg --print-architecture)
if [ "${KEYSHOAL_SKIP_BUILD:-}" != 1 ]; then
  cargo build --release --locked -p keyshoal-gtk -p keyshoal-chrome-host
fi
binary=$root/target/release/keyshoal
relay=$root/target/release/keyshoal-chrome-host
for file in "$binary" "$relay"; do
  [ -x "$file" ] || { echo "No $file" >&2; exit 1; }
done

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

# The Chrome companion: the relay, its installer and the extension.
chrome=$pkg/usr/lib/keyshoal/chrome
install -m 0755 -s "$relay" "$chrome/keyshoal-chrome-host"
mkdir -p "$chrome/extension"
for file in extension/*; do
  install -m 0644 "$file" "$chrome/extension/"
done

# The extension's ID comes from the public key in its manifest ("key"): the
# first 32 hex digits of its SHA-256, written with the letters a to p.
key=$(sed -n 's/^ *"key": *"\([A-Za-z0-9+/=]*\)",*$/\1/p' extension/manifest.json)
[ -n "$key" ] || { echo 'extension/manifest.json has no "key".' >&2; exit 1; }
extension_id=$(printf '%s' "$key" | base64 -d | sha256sum | cut -c1-32 | tr 0-9a-f a-p)
# Chrome reads these system-wide folders for every user and profile, so no
# one registers the relay by hand. They are ordinary package files, not
# conffiles: removing the package removes them.
for dir in /etc/opt/chrome /etc/chromium /etc/opt/chrome_for_testing; do
  mkdir -p "$pkg$dir/native-messaging-hosts"
  printf '{"name":"com.keyshoal.desktop","description":"Keyshoal local vault bridge","path":"/usr/lib/keyshoal/chrome/keyshoal-chrome-host","type":"stdio","allowed_origins":["chrome-extension://%s/"]}\n' \
    "$extension_id" > "$pkg$dir/native-messaging-hosts/com.keyshoal.desktop.json"
  chmod 0644 "$pkg$dir/native-messaging-hosts/com.keyshoal.desktop.json"
done

cat > "$pkg/usr/share/doc/keyshoal/README" <<'EOF'
Keyshoal for Ubuntu: a local-first password manager.

Chrome autofill: the package registers Keyshoal's helper with Google Chrome
and Chromium. In Keyshoal choose Chrome… in the main menu, then in
chrome://extensions turn on Developer mode, choose Load unpacked and select
/usr/lib/keyshoal/chrome/extension.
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

# The Electron app, now removed, came in two packages with the conffile
# /etc/apparmor.d/keyshoal (docs/linux.md, "Upgrades from the Electron app"):
# - `keyshoal` before 0.3.0. On that upgrade, unload its profile and remove
#   the file (dpkg would keep an obsolete conffile).
# - `keyshoal-electron`, which this package replaces. apt removes it, and its
#   prerm unloads the profile; the file stays with the removed package until
#   it is purged. That is harmless (the profile only lets the missing
#   /opt/keyshoal/keyshoal create user namespaces), and this package does
#   not delete another package's conffile: postinst says how to purge it.
# Both times, say where the Chrome extension went.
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
moved() {
  cat >&2 <<'MSG'
keyshoal: this is now the native GTK app. The Chrome extension moved from
/opt/keyshoal/chrome to /usr/lib/keyshoal/chrome. In chrome://extensions,
remove the old Keyshoal extension, then choose Load unpacked with
/usr/lib/keyshoal/chrome/extension. The package registers its helper with
Chrome, so there is no script to run.
The new app uses a new vault format: create or join a vault in it.
MSG
}
if [ "$1" = configure ] && [ -n "$2" ] && dpkg --compare-versions "$2" lt 0.3.0~; then
  rm -f /etc/apparmor.d/cache/keyshoal /var/cache/apparmor/*/keyshoal
  moved
elif [ "$1" = configure ] &&
     [ "$(dpkg-query -W -f='${db:Status-Status}' keyshoal-electron 2>/dev/null)" = config-files ]; then
  moved
  cat >&2 <<'MSG'
keyshoal: the Electron app's package, keyshoal-electron, is removed. Its
AppArmor profile /etc/apparmor.d/keyshoal is unloaded but stays on disk
until you purge that package:
  sudo apt purge keyshoal-electron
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
