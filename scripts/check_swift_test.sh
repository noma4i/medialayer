#!/usr/bin/env bash
# check_swift_test.sh [<simulator UDID> | <xcodebuild destination> | --tvos [<extra xcodebuild argument>...]]: the Swift package tests on an iOS or a tvOS Simulator.
# --tvos runs them on the Apple TV simulator in ML_TV_SIMULATOR_UDID. When the variable is unset, the first booted Apple TV simulator runs them, else the first available one.
# Without an argument, or with an empty one, the simulator UDID in ML_SIMULATOR_UDID runs them. When the variable is unset, the first booted iPhone simulator runs them, else the first available one. Extra arguments such as -only-testing:<target>/<suite> or -derivedDataPath <dir> go to xcodebuild.
# A simulator known by UDID is booted and gets its accessibility switched on first, because SwiftUI builds no accessibility tree while it is off.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
uuid='[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}'
destination="${1:-}"
case "$destination" in
  --tvos)
    if [ -n "${ML_TV_SIMULATOR_UDID+set}" ]; then
      udid="$ML_TV_SIMULATOR_UDID"
      [[ $udid =~ ^$uuid$ ]] || { echo "check_swift_test: ML_TV_SIMULATOR_UDID is not a simulator UDID: '$udid'" >&2; exit 1; }
    else
      devices="$(xcrun simctl list devices available 'Apple TV')"
      booted="$(grep -F '(Booted)' <<< "$devices" || true)"
      udid="$(grep -oE "$uuid" <<< "$booted$devices" | sed -n 1p)"
      [ -n "$udid" ] || { echo "check_swift_test: no Apple TV simulator is available" >&2; exit 1; }
    fi
    destination="platform=tvOS Simulator,id=$udid"
    ;;
  *=*) ;;
  "")
    if [ -n "${ML_SIMULATOR_UDID+set}" ]; then
      udid="$ML_SIMULATOR_UDID"
      [[ $udid =~ ^$uuid$ ]] || { echo "check_swift_test: ML_SIMULATOR_UDID is not a simulator UDID: '$udid'" >&2; exit 1; }
    else
      devices="$(xcrun simctl list devices available iPhone)"
      booted="$(grep -F '(Booted)' <<< "$devices" || true)"
      udid="$(grep -oE "$uuid" <<< "$booted$devices" | sed -n 1p)"
      [ -n "$udid" ] || { echo "check_swift_test: no iPhone simulator is available" >&2; exit 1; }
    fi
    destination="platform=iOS Simulator,id=$udid"
    ;;
  *) destination="platform=iOS Simulator,id=$destination" ;;
esac
if [ "$#" -gt 0 ]; then shift; fi
derived=(-derivedDataPath "$root/.artifacts/DD.noindex")
for argument in "$@"; do
  if [ "$argument" = -derivedDataPath ]; then derived=(); fi
done
destination_id="(^|,)id=($uuid)(,|$)"
if [[ $destination =~ $destination_id ]]; then
  udid="${BASH_REMATCH[2]}"
  xcrun simctl bootstatus "$udid" -b > /dev/null
  for key in ApplicationAccessibilityEnabled AccessibilityEnabled; do
    xcrun simctl spawn "$udid" defaults write com.apple.Accessibility "$key" -bool true 2> /dev/null ||
      { echo "check_swift_test: cannot switch $key on in simulator $udid" >&2; exit 1; }
  done
fi
exec xcodebuild test -workspace "$root/MediaLayer" -scheme MediaLayer-Package -destination "$destination" ${derived[@]+"${derived[@]}"} "$@"
