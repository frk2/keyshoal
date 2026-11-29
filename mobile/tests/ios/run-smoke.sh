#!/usr/bin/env bash
# Runs the iOS Simulator smoke test (smoke.yaml) on macOS, for CI.
#   bash mobile/tests/ios/run-smoke.sh <Keyshoal.app> <evidence dir>
# Installs the Maestro CLI version in maestro.version into build/maestro,
# after checking the download against maestro.sha256, boots an iPhone
# simulator, installs the app and runs the flow. The console log keeps no
# typed text, and Maestro's debug output is left out of the evidence.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
app=$1
out=$2
mkdir -p "$out"
out=$(cd "$out" && pwd)

version=$(cat "$here/maestro.version")
tools="$root/build/maestro"
if [ ! -x "$tools/maestro/bin/maestro" ]; then
  mkdir -p "$tools"
  curl -fsSL --retry 3 -o "$tools/maestro.zip" \
    "https://github.com/mobile-dev-inc/Maestro/releases/download/$version/maestro.zip"
  (cd "$tools" && shasum -a 256 -c "$here/maestro.sha256")
  unzip -q -o "$tools/maestro.zip" -d "$tools"
fi
maestro="$tools/maestro/bin/maestro"
export MAESTRO_CLI_NO_ANALYTICS=1 MAESTRO_CLI_ANALYSIS_NOTIFICATION_DISABLED=true
# The XCTest driver can take minutes to start on a shared CI runner.
export MAESTRO_DRIVER_STARTUP_TIMEOUT=240000

udid=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
for runtime in sorted(devices, reverse=True):
    if "iOS" not in runtime:
        continue
    for d in devices[runtime]:
        if d["name"].startswith("iPhone") and d.get("isAvailable"):
            print(d["udid"]); sys.exit()
sys.exit("no iPhone simulator")')
echo "Simulator $udid"
xcrun simctl boot "$udid" 2>/dev/null || true
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"

# Maestro writes screenshots only into its own output folder, with other
# files; only the screenshots are copied into the evidence.
shots=$(mktemp -d)
run_flow() {
  "$maestro" --device "$udid" test \
    --debug-output "${TMPDIR:-/tmp}/maestro-debug" \
    --test-output-dir "$shots" "$here/smoke.yaml" 2>&1 \
    | grep --line-buffered -vE 'Input text|inputText|Paste text|output\.(key|g0|g1)' \
    | tee "$out/ios-smoke.log"
  return "${PIPESTATUS[0]}"
}
set +e
run_flow
status=$?
# Retry once when only the test driver failed to start; the app wasn't reached.
if [ "$status" -ne 0 ] && grep -q 'iOS driver not ready in time' "$out/ios-smoke.log"; then
  echo "Maestro's iOS driver did not start; trying once more."
  run_flow
  status=$?
fi
set -e
find "$shots" -name 'ios-*.png' -exec cp {} "$out/" \;
rm -rf "$shots"

if [ "$status" -ne 0 ]; then
  xcrun simctl io "$udid" screenshot "$out/ios-failure.png" || true
  exit 1
fi
node "$root/mobile/tests/check-screens.mjs" "$out" \
  ios-01-welcome ios-02-create ios-03-kit ios-04a-share-sheet ios-04-locked-with-sheet-closed ios-05-kit-after-lock \
  ios-06-check ios-07-vault-empty ios-08-detail ios-09-detail-revealed ios-10-list ios-11-devices \
  ios-12-settings ios-13-unlock ios-14-unlock-wrong ios-15-change-passphrase ios-16-forgot \
  ios-17-recovered ios-18-delete ios-19-deleted
