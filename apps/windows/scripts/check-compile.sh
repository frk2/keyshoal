#!/bin/sh
# Type-checks the WinUI app on Linux or macOS. The app has no .xaml files, so
# only the Windows-only packaging steps (manifest merge, PRI) are skipped.
# The real build and every test run on the windows-2025 CI runner.
set -eu
cd "$(dirname "$0")/.."
exec dotnet build src/Keyshoal.App/Keyshoal.App.csproj -nologo -v quiet \
  -p:EnableWindowsTargeting=true -p:WindowsAppSDKSelfContained=false -p:EnableMsixTooling=false -p:AppxGeneratePriEnabled=false "$@"
