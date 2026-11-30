#!/usr/bin/env bash
# Runs the iOS Simulator smoke test (smoke.yaml) on macOS, for CI.
#   bash mobile/tests/ios/run-smoke.sh <Keyshoal.app> <evidence dir>
# Installs the Maestro CLI version in maestro.version into build/maestro,
# after checking the download against maestro.sha256, boots an iPhone
# simulator, installs the app and runs the flow. The console log keeps no
# typed text, and Maestro's debug output is left out of the evidence except,
# for a failed step, its masked view hierarchy and screenshot.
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

udid=$(bash "$here/boot-simulator.sh")
echo "Simulator $udid"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"

# Maestro writes screenshots only into its own output folder, with other
# files; only the screenshots are copied into the evidence.
shots=$(mktemp -d)
run_flow() {
  rm -rf "${TMPDIR:-/tmp}/maestro-debug"
  "$maestro" --device "$udid" test \
    --debug-output "${TMPDIR:-/tmp}/maestro-debug" \
    --test-output-dir "$shots" "$here/smoke.yaml" 2>&1 \
    | grep --line-buffered -vE 'Input text|inputText|Paste text|output\.(key|g0|g1)' \
    | tee "$out/ios-smoke.log"
  return "${PIPESTATUS[0]}"
}
# Why the flow failed: the failed command's type and error message from
# Maestro's command log, and the exception types in its log. Typed text is
# never printed: an input command's message is withheld.
failure_reason() {
  python3 - "$shots" "${TMPDIR:-/tmp}/maestro-debug" <<'PY' || true
import json, pathlib, sys
roots = [pathlib.Path(p) for p in sys.argv[1:]]
def walk(node):
    if isinstance(node, dict):
        meta = node.get("metadata")
        if isinstance(meta, dict) and meta.get("status") == "FAILED":
            command = node.get("command")
            kind = next(iter(command), "?") if isinstance(command, dict) else "?"
            error = meta.get("error") or {}
            message = error.get("message", "") if isinstance(error, dict) else str(error)
            if any(word in kind.lower() for word in ("input", "paste", "copy")):
                message = "(message withheld: the command handles typed text)"
            print(f"Failed command: {kind}: {message[:400]}")
        for value in node.values():
            walk(value)
    elif isinstance(node, list):
        for value in node:
            walk(value)
for path in sorted(p for root in roots for p in root.rglob("commands-*.json")):
    try:
        walk(json.loads(path.read_text()))
    except (OSError, ValueError):
        pass
kinds = set()
for path in (p for root in roots for p in root.rglob("maestro.log")):
    for line in path.read_text(errors="replace").splitlines():
        for word in line.replace("(", " ").replace(":", " ").split():
            if word.endswith(("Exception", "Error")) and word.replace(".", "").replace("$", "").isalnum():
                kinds.add(word)
if kinds:
    print("Exceptions in Maestro's log: " + ", ".join(sorted(kinds)))
PY
}

# The screen as Maestro read it when a step failed: Maestro saves the
# failed step's view hierarchy and a screenshot taken with it. Kept: each
# element's id, label and bounds, recovery-key groups and typed field values
# masked, and the screenshot. Comparing the two shows whether the app had not
# drawn the expected state yet or Maestro read a stale accessibility tree.
failure_hierarchy() {
  python3 - "$out" "$1" "$shots" "${TMPDIR:-/tmp}/maestro-debug" <<'PY' || true
import json, pathlib, re, shutil, sys
out, attempt = pathlib.Path(sys.argv[1]), sys.argv[2]
roots = [pathlib.Path(p) for p in sys.argv[3:]]
group = re.compile(r"\b[0-9A-Z]{4}\b")
def mask(element_id, text):
    if element_id.startswith(("check-group", "kit-group", "create-", "unlock-", "editor-password")):
        return "<masked>" if text else ""
    return group.sub("####", text)
lines = []
def walk(node, depth):
    a = node.get("attributes") or {}
    element_id = a.get("resource-id") or ""
    label = " | ".join(t for t in (a.get("text"), a.get("accessibilityText"), a.get("value")) if t)
    if element_id or label:
        lines.append(f"{'  ' * min(depth, 20)}{element_id or '-'} [{mask(element_id, label)}] {a.get('bounds', '')}"
                     f"{' disabled' if node.get('enabled') is False else ''}")
    for child in node.get("children") or []:
        walk(child, depth + 1)
for path in sorted(p for root in roots for p in root.rglob("screen-hierarchy/*.json")):
    lines.append(f"== {path.name}")
    try:
        walk(json.loads(path.read_text()), 0)
    except (OSError, ValueError) as error:
        lines.append(f"(unreadable: {error})")
    shot = path.parent.parent / "screenshots" / (path.stem + ".png")
    if shot.exists():
        shutil.copy(shot, out / f"ios-failure-step-{attempt}.png")
        lines.append(f"(screenshot taken with it: ios-failure-step-{attempt}.png)")
if not lines:
    lines.append("Maestro saved no failure hierarchy.")
(out / f"failure-hierarchy-{attempt}.txt").write_text("\n".join(lines) + "\n")
print(f"Failure hierarchy: {out}/failure-hierarchy-{attempt}.txt")
PY
}

# The host's free memory every 15 seconds, to show whether memory pressure
# ends the driver or the app.
(while :; do
   printf '%s %s\n' "$(date +%T)" "$(memory_pressure -Q 2>/dev/null | tail -1)"
   sleep 15
 done) > "$out/host-memory.log" 2>&1 &
sampler=$!
trap 'kill "$sampler" 2>/dev/null || true' EXIT
diagnose() {
  bash "$here/driver-diagnostics.sh" "$udid" "$since" "$out/driver-diagnostics-$1.txt" \
    "$shots" "${TMPDIR:-/tmp}/maestro-debug" || true
}

# Whether the failed attempt was the tooling's, not the app's: Maestro's
# XCTest driver died, or the app was never reached. The driver dies when an
# accessibility query of SpringBoard's status bars races the keyboard closing
# (Maestro issue 3538, open in 2.13.0): XCTest records a failure that ends
# the test hosting the driver's server, and Maestro reports the device
# unreachable. A failed assertion is never retried.
tooling_failure() {
  ! grep -q 'Launch app .*COMPLETED' "$out/ios-smoke.log" && return 0
  grep -rqsE 'DeviceUnreachableException|Transport unreachable|testHttpServer\] : ' \
    --include='maestro.log' --include='xctest*.log' "$shots" "${TMPDIR:-/tmp}/maestro-debug"
}

set +e
attempt=1
while :; do
  since=$(date +%s)
  run_flow
  status=$?
  [ "$status" -eq 0 ] && break
  failure_reason
  failure_hierarchy "attempt-$attempt"
  diagnose "attempt-$attempt"
  if [ "$attempt" -ge 3 ] || ! tooling_failure; then
    break
  fi
  # Each attempt is a fresh install (launchApp clears state and keychain).
  cp "$out/ios-smoke.log" "$out/ios-smoke-attempt-$attempt.log"
  echo "Attempt $attempt failed in the test driver, not the app; running the flow again."
  attempt=$((attempt + 1))
  rm -rf "$shots" && shots=$(mktemp -d)
done
set -e
find "$shots" -name 'ios-*.png' -exec cp {} "$out/" \;
rm -rf "$shots"

if [ "$status" -ne 0 ]; then
  xcrun simctl io "$udid" screenshot "$out/ios-failure.png" || true
  exit 1
fi
node "$root/mobile/tests/check-screens.mjs" "$out" \
  ios-01-welcome ios-02-create ios-03-kit ios-04a-share-sheet ios-04-locked-with-sheet-closed \
  ios-06-check ios-07-vault-empty ios-08-detail ios-09-detail-revealed ios-09a-history-masked ios-09b-history-revealed ios-10-list ios-11-devices \
  ios-12-settings ios-13-unlock ios-14-unlock-wrong ios-15-change-passphrase ios-16-forgot \
  ios-17-recovered ios-18-delete ios-19-deleted
