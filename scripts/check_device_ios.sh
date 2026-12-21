#!/usr/bin/env bash
# check_device_ios.sh <device UDID>: runs the MediaLayerProbe tests on a real iPhone (real camera and microphone) and saves the run under target/device-ios/<time>/.
# The team comes from probe/ios/Local.xcconfig (untracked, see Local.xcconfig.example) or from the environment DEVELOPMENT_TEAM and PROBE_BUNDLE_ID.
# Phases: build both schemes, ProbeGrants (testGrants, answers the prompts), hosted MediaLayerProbe, recovery on any failure, cleanup, final screenshot.
# PROBE_RESET=1 runs only MediaResetTests (INV-AUDIO-121, resets the media services of the phone): build ProbeGrants, phase reset, cleanup, final screenshot.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
udid="${1:-}"
[ -n "$udid" ] || { echo "usage: check_device_ios.sh <device UDID>" >&2; exit 2; }
project="$root/probe/ios"
run="$root/target/device-ios/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$run"
chmod 700 "$run"
stall="${PROBE_STALL_S:-30}"; [ "$stall" -le 30 ] || stall=30  # no phone phase waits silently for more than 30 s
poll="${PROBE_POLL_S:-1}" settle="${PROBE_SETTLE_S:-3}"
build_stall="${PROBE_BUILD_STALL_S:-120}"
status=0 child="" grants_started=0 grants_ok=0 hosted_ok=0 bundle="" runner=""
reset_only=""; [ "${PROBE_RESET:-}" != 1 ] || reset_only=1  # grants_started then means: the reset tests ran on the phone

phase() { echo "PHASE $1" | tee -a "$run/phases.log"; }
shot() { xcrun devicectl device capture screenshot --device "$udid" --destination "$1" > /dev/null 2>&1; }
kill_tree() { local p; for p in $(pgrep -P "$1" 2>/dev/null || true); do kill_tree "$p"; done; kill "$1" 2>/dev/null || true; }

# watched <name> <log> <stall s> <max s> <command...>: no log growth for <stall> s, or <max> s in total = screenshot, kill only this invocation, rc 124.
watched() {
  local name="$1" log="$2" idle_max="$3" max="$4" last=-1 size rc=0; shift 4
  local idle=$SECONDS start=$SECONDS
  "$@" > "$log" 2>&1 &
  child=$!
  while kill -0 "$child" 2>/dev/null; do
    size="$(wc -c < "$log")"
    if [ "$size" != "$last" ]; then last="$size"; idle=$SECONDS; fi
    if [ $((SECONDS - idle)) -ge "$idle_max" ] || [ $((SECONDS - start)) -ge "$max" ]; then
      echo "check_device_ios: $name made no progress for ${idle_max}s or ran over ${max}s, aborting it" >&2
      [ "$grants_started" -eq 0 ] || shot "$run/stall-$name.png" || true  # nothing is on the phone before the grant phase
      kill_tree "$child"; wait "$child" 2>/dev/null || true; child=""
      return 124
    fi
    sleep "$poll"
  done
  wait "$child" || rc=$?
  child=""
  return "$rc"
}

sign=()
[ -z "${DEVELOPMENT_TEAM:-}" ] || sign+=("DEVELOPMENT_TEAM=$DEVELOPMENT_TEAM")
[ -z "${PROBE_BUNDLE_ID:-}" ] || sign+=("PROBE_BUNDLE_ID=$PROBE_BUNDLE_ID")
# PROBE_ONLY: space-separated test names (MediaLayerProbeTests/ProbeTests/<test>) to run only those, for a single question on the shared phone. Hosted scheme only.
only=()
for name in ${PROBE_ONLY:-}; do only+=("-only-testing:$name"); done
# -collect-test-diagnostics never: after a failed test xcodebuild would gather a silent sysdiagnose, longer than the 30 s stall guard.
xb() { local action="$1" scheme="$2" dd="$3"; shift 3
  xcodebuild "$action" -project "$project/MediaLayerProbe.xcodeproj" -scheme "$scheme" -destination "platform=iOS,id=$udid" \
    -allowProvisioningUpdates -collect-test-diagnostics never -derivedDataPath "$dd" ${sign[@]+"${sign[@]}"} "$@"; }
gdd="$run/DerivedData-grants" hdd="$run/DerivedData"
probe_run="$(basename "$run")"

# Passes only with rc 0, the test case line "passed" and the PROBE_GRANTS_CLEAR marker of the test.
grants_run() { local test="$1" name="$2" rc=0
  watched "$name" "$run/$name.log" "$stall" 120 xb test-without-building ProbeGrants "$gdd" "-only-testing:GrantTests/GrantTests/$test" \
    -parallel-testing-enabled NO -resultBundlePath "$run/$name.xcresult" || rc=$?
  [ "$rc" -eq 0 ] && case_passed "$run/$name.log" "GrantTests.$test" && grep -q 'PROBE_GRANTS_CLEAR' "$run/$name.log"; }

# Exact executable names of the own probe app and the own runner, never a substring.
probe_pids() {
  xcrun devicectl device info processes --device "$udid" --json-output "$run/processes.json" > /dev/null 2>&1 || { echo "?"; return; }
  python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(" ".join(str(p["processIdentifier"]) for p in d.get("result",{}).get("runningProcesses",[]) if p.get("executable","").rstrip("/").split("/")[-1] in ("MediaLayerProbe","GrantTests-Runner")))' "$run/processes.json"
}

# The IDs come from the Info.plist of the built products, before the phone is used: the same probe in both schemes, the configured ID, the runner suffix.
plist_id() { plutil -extract CFBundleIdentifier raw -o - "$1/Info.plist" 2>/dev/null; }
verify_ids() {
  local want="${PROBE_BUNDLE_ID:-$(sed -n 's/^PROBE_BUNDLE_ID *= *//p' "$project/Local.xcconfig")}" p="Build/Products/Debug-iphoneos" h g r
  want="${want:-com.noma4i.medialayer.probe}"
  local hosted_dd="$hdd"; [ -z "$reset_only" ] || hosted_dd="$gdd"  # the reset run builds no hosted scheme
  h="$(plist_id "$hosted_dd/$p/MediaLayerProbe.app")"; g="$(plist_id "$gdd/$p/MediaLayerProbe.app")"; r="$(plist_id "$gdd/$p/GrantTests-Runner.app")"
  if [ -z "$h" ] || [ "$h" != "$g" ] || [ "$h" != "$want" ] || [ "$r" != "$want.granttests.xctrunner" ]; then
    echo "check_device_ios: built products do not match (hosted '$h', grants '$g', runner '$r', expected '$want'), the phone is not used" >&2
    return 1
  fi
  bundle="$want" runner="$r"
}

# Passed XCTest cases of a log as exact "Class.method" lines. Reads both formats: Test Case '-[Module.Class method]' passed and Test case 'Class.method()' passed.
passed_cases() {
  sed -n -E "s/^[[:space:]]*Test [Cc]ase '([^']*)' passed.*/\\1/p" "$1" | sed -E -e 's/^-\[(.*) ([^ ]+)\]$/\1.\2/' -e 's/\(\)$//' -e 's/^(.*\.)?([^.]+\.[^.]+)$/\2/'
}
# Literal check: the exact Class.method passed, no prefix or pattern match.
case_passed() { grep -Fxq -- "$2" <<< "$(passed_cases "$1")"; }

# PROBE_RESET: both tests of MediaResetTests by exact name. No prompt is raised, a test fails on any alert and names it.
reset_run() { local rc=0 test only_reset=() log="$run/xcodebuild.log"
  local tests="testResumesAfterReset testPausedStaysPaused"
  for test in $tests; do only_reset+=("-only-testing:GrantTests/MediaResetTests/$test"); done
  watched reset "$log" "$stall" 480 xb test-without-building ProbeGrants "$gdd" "${only_reset[@]}" \
    -parallel-testing-enabled NO -resultBundlePath "$run/reset.xcresult" || rc=$?
  [ "$rc" -eq 0 ] || return 1
  for test in $tests; do case_passed "$log" "MediaResetTests.$test" || return 1; done
}

# Hosted proof: real passed test cases, and the exact class and method of every PROBE_ONLY name among them. rc 0 with 0 tests is no proof.
hosted_proof() {
  local n m log="$run/xcodebuild.log"
  [ -n "$(passed_cases "$log")" ] || return 1
  for n in ${PROBE_ONLY:-}; do m="${n##*/}"; n="${n%/*}"; case_passed "$log" "${n##*/}.${m%%(*}" || return 1; done
}

# Runs on every exit, also after INT and TERM. The prompt is cleared first, then the probe app and its own runner leave the phone.
cleanup() {
  local rc=$? gone=0 pids pid
  trap - EXIT INT TERM
  set +e
  [ "$status" -ne 0 ] || status=$rc
  [ -z "$child" ] || { kill_tree "$child"; wait "$child" 2>/dev/null; }
  if [ "$grants_started" -eq 0 ]; then
    # Nothing ran on the phone: no copy, uninstall or screenshot, no device call at all.
    echo "verdict: FAIL before the phone was used ($run)"
    exit "$status"
  fi
  if [ -z "$reset_only" ] && [ "$grants_started" -eq 1 ] && ! { [ "$grants_ok" -eq 1 ] && [ "$hosted_ok" -eq 1 ]; }; then
    phase recovery
    if ! grants_run testDismissPending recover; then
      shot "$run/recovery-failed.png"
      echo "URGENT: a prompt of MediaLayerProbe may still be on $udid. The probe app was NOT uninstalled. Look at the phone, press Don't Allow by hand, see $run/recovery-failed.png" >&2
      echo "verdict: FAIL urgent manual recovery ($run)"
      exit 3
    fi
  fi
  phase cleanup
  # The files the tests wrote: the clips, the first frames and probe.log of the app container.
  mkdir -p "$run/files"
  [ -n "$reset_only" ] || xcrun devicectl device copy from --device "$udid" --domain-type appDataContainer --domain-identifier "$bundle" \
    --source "Documents/probe/$probe_run" --destination "$run/files" > "$run/copy.log" 2>&1 || echo "check_device_ios: the files were not copied, see $run/copy.log" >&2
  # The phone is shared: the probe app never stays alive after a run, checked, not assumed.
  # The test host can come back a moment after xcodebuild returns, so the check repeats until the app has stayed gone for two looks in a row.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    pids="$(probe_pids)"
    if [ -z "$pids" ]; then
      gone=$((gone + 1))
      [ "$gone" -ge 2 ] && break
    else
      gone=0
      for pid in $pids; do [ "$pid" = "?" ] || xcrun devicectl device process terminate --device "$udid" --pid "$pid" > /dev/null 2>&1; done
    fi
    sleep "$settle"
  done
  # Nothing can bring it back afterwards (an automation runner bound to it re-fronts it): the probe app and the own GrantTests runner leave the phone.
  local id removed=1
  for id in "$bundle" "$runner"; do
    xcrun devicectl device uninstall app --device "$udid" "$id" >> "$run/uninstall.log" 2>&1 || {
      echo "check_device_ios: $id was NOT uninstalled, see $run/uninstall.log" >&2
      removed=0 status=1
    }
  done
  if [ "$gone" -lt 2 ]; then
    echo "check_device_ios: the probe app is STILL RUNNING on $udid, terminate it by hand" >&2
    status=1
  elif [ "$removed" -eq 1 ]; then
    echo "check_device_ios: probe app terminated (gone on two checks ${settle} s apart) and uninstalled"
  fi
  phase final-proof
  if shot "$run/final.png" && [ -s "$run/final.png" ]; then
    echo "HUMAN CHECK REQUIRED: open $run/final.png, confirm no probe app and no dialog, then hand back. Never send automatically."
  else
    echo "check_device_ios: the final screenshot after the uninstall failed, no proof" >&2
    status=1
  fi
  if [ -n "$reset_only" ]; then grep '^PROBE_RESET ' "$run/xcodebuild.log" 2>/dev/null; fi
  grep -h '^PROBE ' "$run/xcodebuild.log" "$run"/files/probe.log "$run"/files/*/probe.log 2>/dev/null | sort -u
  grep -E "Test Suite 'All tests'|Executed [0-9]+ tests|TEST (SUCCEEDED|FAILED)|error:" "$run/xcodebuild.log" 2>/dev/null | tail -n 12
  if [ "$status" -eq 0 ]; then echo "verdict: PASS ($run)"; else echo "verdict: FAIL ($run)"; fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [ ! -f "$project/Local.xcconfig" ]; then
  [ -n "${DEVELOPMENT_TEAM:-}" ] || { echo "check_device_ios: give DEVELOPMENT_TEAM or create probe/ios/Local.xcconfig" >&2; exit 2; }
  : > "$project/Local.xcconfig"
fi

# The device slice of the local xcframework; a framework that already has it is kept.
if ! grep -q 'ios-arm64</string>' "$root/MediaLayer/MediaLayerFFI.xcframework/Info.plist" 2>/dev/null; then
  PATH="$(dirname "$(rustup which rustc)"):$PATH" bash "$root/scripts/build_ios.sh" --device
fi

(cd "$project" && xcodegen generate --quiet)
schemes="ProbeGrants MediaLayerProbe"; [ -z "$reset_only" ] || schemes=ProbeGrants
for scheme in $schemes; do
  phase "build-$scheme"
  dd="$hdd"; [ "$scheme" != ProbeGrants ] || dd="$gdd"
  watched "build-$scheme" "$run/build-$scheme.log" "$build_stall" 600 xb build-for-testing "$scheme" "$dd" || { echo "check_device_ios: build for testing of $scheme failed" >&2; exit 1; }
done
verify_ids || exit 1

if [ -n "$reset_only" ]; then
  phase reset
  grants_started=1
  reset_run || { echo "check_device_ios: the media reset tests failed or did not both pass, see $run/xcodebuild.log" >&2; exit 1; }
  exit 0
fi

phase grants
grants_started=1
if grants_run testGrants grants; then
  grants_ok=1
else
  echo "check_device_ios: no grant proof (passed test case and PROBE_GRANTS_CLEAR), the hosted tests are not run" >&2
  exit 1
fi

phase hosted
# TEST_RUNNER_ variables reach the test process as PROBE_RUN: one folder per run, never wiped by the tests.
if TEST_RUNNER_PROBE_RUN="$probe_run" watched hosted "$run/xcodebuild.log" "$stall" 600 xb test-without-building MediaLayerProbe "$hdd" \
    -resultBundlePath "$run/result.xcresult" ${only[@]+"${only[@]}"} && hosted_proof; then
  hosted_ok=1
else
  echo "check_device_ios: the hosted tests failed or no selected test case passed" >&2
  status=1
fi
