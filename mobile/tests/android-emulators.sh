#!/bin/sh
# Starts headless Android emulators one after another, waits for each to boot,
# turns off animations and installs an APK.
#   sh mobile/tests/android-emulators.sh <apk> <count> [system image]
# The AVDs are named ks1, ks2… and get serials emulator-5554, emulator-5556…
set -eu
apk=$1
count=${2:-1}
image=${3:-system-images;android-36;google_apis;x86_64}
logs=${KEYSHOAL_EMULATOR_LOGS:-${TMPDIR:-/tmp}}
# avdmanager and the emulator must look in the same place.
export ANDROID_AVD_HOME=${ANDROID_AVD_HOME:-$HOME/.android/avd}
mkdir -p "$ANDROID_AVD_HOME"

emulator -accel-check || true
i=1
while [ "$i" -le "$count" ]; do
  avd="ks$i"
  serial="emulator-$((5552 + 2 * i))"
  echo no | avdmanager create avd -n "$avd" -k "$image" -d pixel_7 --force > /dev/null
  if [ ! -f "$ANDROID_AVD_HOME/$avd.ini" ]; then
    echo "avdmanager did not write $ANDROID_AVD_HOME/$avd.ini; AVDs found:" >&2
    find "$HOME" -maxdepth 4 -name '*.ini' -path '*avd*' >&2 || true
    exit 1
  fi
  nohup emulator -avd "$avd" -port "$((5552 + 2 * i))" -no-window -no-audio -no-boot-anim -no-snapshot \
    -gpu swiftshader_indirect -memory 3072 -cores 2 > "$logs/$avd.log" 2>&1 &
  echo "Booting $avd as $serial…"
  started=$(date +%s)
  until [ "$(adb -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do
    if [ $(( $(date +%s) - started )) -gt 900 ]; then
      echo "$avd did not boot in 15 minutes." >&2
      tail -50 "$logs/$avd.log" >&2
      exit 1
    fi
    sleep 5
  done
  echo "$avd booted in $(( $(date +%s) - started )) s."
  for scale in window_animation_scale transition_animation_scale animator_duration_scale; do
    adb -s "$serial" shell settings put global "$scale" 0
  done
  adb -s "$serial" install -r "$apk"
  i=$((i + 1))
done
