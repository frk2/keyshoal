#!/bin/sh
# Runs a command in a private headless session: its own Xvfb display, its own
# D-Bus session bus (so its own AT-SPI bus), and no window manager.
#   tests/gtk/headless.sh [-s WxH] COMMAND [ARGS...]
# Set KEYSHOAL_XVFB to use an Xvfb other than the one on PATH.
set -eu
size=1280x860
if [ "${1-}" = -s ]; then size=$2; shift 2; fi
[ $# -gt 0 ] || { echo 'Usage: headless.sh [-s WxH] COMMAND [ARGS...]' >&2; exit 2; }
work=$(mktemp -d)
trap 'kill "$xvfb" 2>/dev/null || true; rm -rf "$work"' EXIT INT TERM
mkfifo "$work/fd"
# shellcheck disable=SC2086
${KEYSHOAL_XVFB:-Xvfb} -displayfd 3 -screen 0 "${size}x24" -nolisten tcp -noreset 3>"$work/fd" >"$work/xvfb.log" 2>&1 &
xvfb=$!
read -r display < "$work/fd" || { cat "$work/xvfb.log" >&2; exit 1; }
export DISPLAY=":$display" GDK_BACKEND=x11 GSK_RENDERER=cairo NO_AT_BRIDGE=0 GTK_A11Y=atspi
unset WAYLAND_DISPLAY
dbus-run-session -- "$@"
