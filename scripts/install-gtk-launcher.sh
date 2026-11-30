#!/bin/sh
# Register a development build with the same desktop ID as the .deb.
#   scripts/install-gtk-launcher.sh [path/to/executable]
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
if [ "$#" -gt 1 ]; then
  echo "Usage: $0 [path/to/executable]" >&2
  exit 2
fi
launcher=${1:-$root/target/debug/keyshoal}
# Keep symlinks (for example, a launcher whose target changes on update).
launcher=$(realpath -s -- "$launcher")
if [ ! -f "$launcher" ] || [ ! -x "$launcher" ]; then
  echo "Not an executable file: $launcher" >&2
  exit 1
fi
case "$launcher" in
  *%*|*'
'*) echo 'The launcher path cannot contain a percent sign or newline.' >&2; exit 1 ;;
esac
command -v desktop-file-install >/dev/null || {
  echo 'Install desktop-file-utils to register the launcher.' >&2
  exit 1
}

data=$root/crates/keyshoal-gtk/data
share=${XDG_DATA_HOME:-$HOME/.local/share}
id=app.keyshoal.Vault
for icon in "scalable/apps/$id.svg" "symbolic/apps/$id-symbolic.svg"; do
  install -Dm 0644 "$data/icons/hicolor/$icon" "$share/icons/hicolor/$icon"
done

# Desktop Exec quoting is distinct from shell quoting. desktop-file-install
# handles the outer key-file escaping.
exec_path=$(printf '%s\n' "$launcher" | sed 's/["`$\\]/\\&/g')
desktop-file-install --dir="$share/applications" \
  --set-key=Exec --set-value="\"$exec_path\"" \
  --set-key=TryExec --set-value="$launcher" "$data/$id.desktop"
