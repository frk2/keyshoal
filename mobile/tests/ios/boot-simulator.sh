#!/usr/bin/env bash
# Picks the iPhone simulator for the smoke test, starts booting it, and
# prints its UDID. It does not wait: the CI job runs this before the build,
# so the simulator's first-boot data migration (2 to 7 minutes on a hosted
# macOS runner) is done by the time run-smoke.sh waits for it. Booting an
# already booted simulator is fine.
#   bash mobile/tests/ios/boot-simulator.sh
set -euo pipefail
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
# simctl boot blocks for minutes on a cold runner; let it finish in the background.
nohup xcrun simctl boot "$udid" >/dev/null 2>&1 &
echo "$udid"
