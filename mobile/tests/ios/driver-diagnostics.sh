#!/usr/bin/env bash
# Writes why Maestro's XCTest driver or the app stopped answering, for a
# failed iOS smoke test: crash reports of the driver and the app, the
# simulator's process terminations, the host's memory pressure, and the
# errors in Maestro's and the driver's logs. Lines that could hold typed text
# (input commands, the test passphrases, recovery-key groups) are left out.
#   bash mobile/tests/ios/driver-diagnostics.sh <udid> <since epoch> <out file> <maestro dir>...
set -uo pipefail
udid=$1 since=$2 out=$3
shift 3
start=$(date -r "$since" '+%Y-%m-%d %H:%M:%S')

redact() {
  grep -viE 'input ?text|typeText|paste|copiedText|fixture-pass|Fixture-Password|(\b[0-9A-Z]{4}-){3}' || true
}

{
  echo "== Host memory now"
  memory_pressure -Q 2>&1 | tail -1
  vm_stat | head -8
  echo
  echo "== Crash reports since the flow started (host and simulator processes)"
  find "$HOME/Library/Logs/DiagnosticReports" -newermt "$start" -type f 2>/dev/null | while read -r f; do
    echo "-- $f"
    head -c 6000 "$f" | redact
    echo
  done
  echo
  echo "== Simulator: terminations and the driver's process"
  xcrun simctl spawn "$udid" log show --style compact --start "$start" --predicate '
    (subsystem == "com.apple.runningboard" AND (eventMessage CONTAINS[c] "termination" OR eventMessage CONTAINS[c] "exit" OR eventMessage CONTAINS[c] "jetsam"))
    OR (process == "testmanagerd")
    OR (process CONTAINS "maestro-driver" AND messageType IN {"error", "fault"})
    OR eventMessage CONTAINS[c] "maestro-driver"' 2>&1 | redact | tail -n 250
  echo
  echo "== Host: memory status and jetsam"
  log show --style compact --start "$start" --predicate '
    eventMessage CONTAINS[c] "memorystatus" OR eventMessage CONTAINS[c] "jetsam"
    OR (process == "CoreSimulatorService" AND messageType IN {"error", "fault"})' 2>&1 | redact | tail -n 120
  for dir in "$@"; do
    [ -d "$dir" ] || continue
    find "$dir" -type f \( -name 'maestro.log' -o -name 'xctest*.log' -o -name 'device-*.log' \) | while read -r f; do
      echo
      echo "== $(basename "$f"): errors and their context"
      grep -nE -A12 'ERROR|WARN|Exception|Unreachable|terminated|crash|Connection refused|EOF' "$f" | redact | tail -n 250
      echo
      echo "== $(basename "$f"): last lines"
      tail -n 60 "$f" | redact
    done
  done
} > "$out" 2>&1
echo "Driver diagnostics: $out"
