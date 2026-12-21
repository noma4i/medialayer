#!/usr/bin/env bash
# check_probe_exit.sh: offline regression of the exit path of check_device_ios.sh. xcrun, xcodebuild and xcodegen are stubs in a temporary PATH.
# No real device, simulator or Xcode is touched: the stubs are checked to win the PATH lookup, an unknown call fails the case.
set -uo pipefail

src="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/check_device_ios.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
fails=0 count=0

bin="$work/bin"; mkdir -p "$bin"
cat > "$bin/stub" <<'STUB'
#!/usr/bin/env bash
# Scripted by env: resetrun=ok|one|fail, grants=ok|nomarker|stall|fail, recover=ok|fail, hosted=ok|fail|hang|zero|wrong, shot, uninstall, xcodegen, build=ok|fail|stall, ids=ok|mismatch.
echo "$(basename "$0") $*" >> "$STUB_LOG"
say() { echo "Test case '$1' passed on 'iPhone'"; }
plist() { mkdir -p "$1"; printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>%s</string></dict></plist>\n' "$2" > "$1/Info.plist"; }
built() { # <scheme> <derivedDataPath>: the products of build-for-testing, plists only
  local p="$2/Build/Products/Debug-iphoneos" id=com.noma4i.medialayer.probe
  [ "$1 $ids" != "MediaLayerProbe mismatch" ] || id=com.example.unrelated
  plist "$p/MediaLayerProbe.app" "$id"
  [ "$1" != ProbeGrants ] || plist "$p/GrantTests-Runner.app" com.noma4i.medialayer.probe.granttests.xctrunner
}
hosted_cases() { # one passed case per -only-testing name, else a default one
  local a n=0; for a in "$@"; do case "$a" in -only-testing:*) say "ProbeTests.${a##*/}()"; n=1 ;; esac; done
  [ "$n" -eq 1 ] || say "ProbeTests.test_default()"
}
case "$(basename "$0") $*" in
  xcodegen*) [ "$xcodegen" != fail ] || exit 1 ;;
  "xcodebuild build-for-testing"*)
    echo "BUILD $*"
    case "$build" in fail) exit 1 ;; stall) sleep 30 ;; esac
    scheme=; dd=; prev=
    for a in "$@"; do [ "$prev" = -scheme ] && scheme=$a; [ "$prev" = -derivedDataPath ] && dd=$a; prev=$a; done
    built "$scheme" "$dd" ;;
  "xcodebuild test-without-building"*ProbeGrants*testGrants*)
    case "$grants" in
      ok) say GrantTests.testGrants; echo PROBE_GRANTS_CLEAR ;;
      apple) echo "Test Case '-[GrantTests.GrantTests testGrants]' passed (1.0 seconds)."; echo PROBE_GRANTS_CLEAR ;;
      prefix) say GrantTests.testGrantsExtra; echo PROBE_GRANTS_CLEAR ;;
      nomarker) say GrantTests.testGrants ;;
      stall) echo "launch"; sleep 30 ;;
      fail) echo "Test case 'GrantTests.testGrants' failed"; exit 1 ;;
    esac ;;
  "xcodebuild test-without-building"*ProbeGrants*MediaResetTests*)
    echo "PROBE_RESET launch stub"
    case "$resetrun" in
      ok) say MediaResetTests.testResumesAfterReset; say MediaResetTests.testPausedStaysPaused ;;
      one) say MediaResetTests.testResumesAfterReset ;;
      fail) echo "Test case 'MediaResetTests.testResumesAfterReset' failed"; exit 1 ;;
    esac ;;
  "xcodebuild test-without-building"*ProbeGrants*testDismissPending*)
    [ "$recover" = ok ] && { say GrantTests.testDismissPending; echo PROBE_GRANTS_CLEAR; } || { echo "still pending"; exit 1; } ;;
  "xcodebuild test-without-building"*MediaLayerProbe*)
    echo "PROBE hosted"
    case "$hosted" in
      ok) hosted_cases "$@"; echo "Test Suite 'All tests' passed" ;;
      wrong) say ProbeTests.test_other ;;
      prefix) say "ProbeTests.${PROBE_ONLY_STUB}Other" ;;
      apple) echo "Test Case '-[MediaLayerProbeTests.ProbeTests ${PROBE_ONLY_STUB}]' passed (5.0 seconds)." ;;
      zero) echo "PRODUCT_BUNDLE_IDENTIFIER = com.example.unrelated"; echo "Executed 0 tests, with 0 failures" ;;
      fail) exit 1 ;;
      hang) sleep 30 ;;
    esac ;;
  "xcrun devicectl device info processes"*) echo '{"result":{"runningProcesses":[]}}' > "${@: -1}" ;;
  "xcrun devicectl device capture screenshot"*) [ "$shot" = ok ] && echo png > "${@: -1}" || exit 1 ;;
  "xcrun devicectl device uninstall app"*) [ "$uninstall" != fail ] || exit 1 ;;
  "xcrun devicectl device copy from"*|"xcrun devicectl device process terminate"*) ;;
  *) echo "UNEXPECTED $*" >> "$STUB_LOG"; exit 99 ;;
esac
STUB
chmod +x "$bin/stub"
for name in xcrun xcodebuild xcodegen; do ln -s stub "$bin/$name"; done

# One case: scenario variables, optional PROBE_ONLY, optional signal after the hosted line. Sets rc, log (stub calls), out (script output).
run_case() {
  local sig="${SIG:-}" fake="$work/fake$count"; count=$((count + 1))
  mkdir -p "$fake/scripts" "$fake/probe/ios" "$fake/MediaLayer/MediaLayerFFI.xcframework"
  cp "$src" "$fake/scripts/check_device_ios.sh"
  echo '<string>ios-arm64</string>' > "$fake/MediaLayer/MediaLayerFFI.xcframework/Info.plist"
  : > "$fake/probe/ios/Local.xcconfig"
  log="$fake/calls.log"; : > "$log"
  for name in xcrun xcodebuild xcodegen; do
    [ "$(PATH="$bin:/usr/bin:/bin" command -v "$name")" = "$bin/$name" ] || { echo "GUARD: $name does not resolve to the stub"; exit 1; }
  done
  PATH="$bin:/usr/bin:/bin" STUB_LOG="$log" PROBE_STALL_S=2 PROBE_BUILD_STALL_S=2 PROBE_POLL_S=0.2 PROBE_SETTLE_S=0.1 \
    grants="${grants:-ok}" recover="${recover:-ok}" hosted="${hosted:-ok}" shot="${shot:-ok}" uninstall="${uninstall:-ok}" \
    PROBE_ONLY_STUB=test_open resetrun="${resetrun:-ok}" PROBE_RESET="${PROBE_RESET:-}" xcodegen="${xcodegen:-ok}" build="${build:-ok}" ids="${ids:-ok}" \
    python3 -I -c 'import os,signal,sys; signal.signal(signal.SIGINT, signal.SIG_DFL); os.execvp("bash", ["bash"] + sys.argv[1:])' \
    "$fake/scripts/check_device_ios.sh" UDID1 > "$fake/out.log" 2>&1 & # a background job ignores INT on entry, python resets it before exec
  local pid=$!
  if [ -n "$sig" ]; then
    for _ in $(seq 50); do grep -q -E "${WAIT:-test-without-building.*-scheme MediaLayerProbe }" "$log" && break; sleep 0.1; done
    sleep 0.3; kill "-$sig" "$pid"
  fi
  wait "$pid"; rc=$?
  out="$(cat "$fake/out.log")"
  ! grep -q UNEXPECTED "$log" || { echo "FAIL: unexpected call"; fails=$((fails + 1)); }
}
line() { grep -n -m1 -E -- "$1" "$log" | cut -d: -f1; }
ok() { count_ok=$((${count_ok:-0} + 1)); }
expect() { # <name> <condition as test expression string>
  if eval "$2"; then ok; else echo "FAIL: $1 [$2]"; fails=$((fails + 1)); fi
}
before() { local a b; a="$(line "$1")"; b="$(line "$2")"; [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]; }
none() { ! grep -q -E -- "$1" "$log"; }

reset() { unset grants recover hosted shot SIG WAIT PROBE_ONLY uninstall xcodegen build ids PROBE_RESET resetrun; }
no_device() { none "^xcrun"; } # not a single device call in the log

echo "case success"; reset; PROBE_ONLY="MediaLayerProbeTests/ProbeTests/test_open" run_case
expect "rc 0" '[ "$rc" -eq 0 ]'
expect "build both before the phone" 'before "build-for-testing.*ProbeGrants" "test-without-building.*ProbeGrants" && before "build-for-testing.*-scheme MediaLayerProbe" "test-without-building.*ProbeGrants"'
expect "grants before hosted" 'before "ProbeGrants.*testGrants" "test-without-building.*-scheme MediaLayerProbe"'
expect "grants single test, parallel off, no PROBE_ONLY" 'grep -E "ProbeGrants.*-only-testing:GrantTests/GrantTests/testGrants.*-parallel-testing-enabled NO" "$log" | grep -v "ProbeTests/ProbeTests" > /dev/null'
expect "PROBE_ONLY reaches hosted only" 'grep -q "scheme MediaLayerProbe .*-only-testing:MediaLayerProbeTests/ProbeTests/test_open" "$log" && ! grep "ProbeGrants" "$log" | grep test_open > /dev/null'
expect "no recovery on success" 'none "testDismissPending"'
expect "uninstall probe and runner" 'grep -q "uninstall app --device UDID1 com.noma4i.medialayer.probe$" "$log" && grep -q "uninstall app --device UDID1 com.noma4i.medialayer.probe.granttests.xctrunner" "$log"'
expect "final screenshot after the last uninstall" 'before "granttests.xctrunner" "capture screenshot.*final.png"'
expect "human check line" 'grep -q "HUMAN CHECK REQUIRED" <<< "$out" && grep -q "verdict: PASS" <<< "$out"'
expect "phase markers" 'grep -q "PHASE grants" <<< "$out" && grep -q "PHASE hosted" <<< "$out" && grep -q "PHASE final-proof" <<< "$out"'

echo "case default selection"; reset; run_case
expect "hosted without only-testing" 'grep "scheme MediaLayerProbe" "$log" | grep "test-without-building" | grep -v -- "-only-testing" > /dev/null'

echo "case grant stall, recovery ok"; reset; grants=stall run_case
expect "rc nonzero, hosted not run" '[ "$rc" -ne 0 ] && none "test-without-building.*-scheme MediaLayerProbe"'
expect "stall screenshot" 'grep -q "capture screenshot.*stall-grants.png" "$log"'
expect "recovery before uninstall" 'before "testDismissPending" "uninstall app"'
expect "final proof after uninstall" 'before "uninstall app" "capture screenshot.*final.png"'
expect "watchdog ended in time" '[ -n "$(line testDismissPending)" ]'

echo "case recovery fails"; reset; grants=stall recover=fail run_case
expect "rc 3 urgent" '[ "$rc" -eq 3 ] && grep -q "URGENT" <<< "$out"'
expect "never uninstalled" 'none "uninstall app" && none "process terminate"'
expect "screen captured" 'grep -q "capture screenshot.*recovery-failed.png" "$log"'
expect "no success claimed" '! grep -q "verdict: PASS" <<< "$out"'

echo "case missing marker"; reset; grants=nomarker run_case
expect "hosted never runs, recovery runs, rc nonzero" 'none "test-without-building.*-scheme MediaLayerProbe" && [ -n "$(line testDismissPending)" ] && [ "$rc" -ne 0 ]'
expect "uninstall after recovery" 'before "testDismissPending" "uninstall app"'

echo "case grants failed"; reset; grants=fail run_case
expect "rc nonzero and recovery first" '[ "$rc" -ne 0 ] && before "testDismissPending" "uninstall app"'

echo "case hosted fails"; reset; hosted=fail run_case
expect "rc nonzero, recovery, then uninstall" '[ "$rc" -ne 0 ] && before "testDismissPending" "uninstall app" && grep -q "verdict: FAIL" <<< "$out"'

echo "case TERM during hosted"; reset; hosted=hang SIG=TERM run_case
expect "rc 143, recovery before uninstall" '[ "$rc" -eq 143 ] && before "testDismissPending" "uninstall app"'
expect "final proof" 'before "uninstall app" "capture screenshot.*final.png"'

echo "case INT during hosted"; reset; hosted=hang SIG=INT run_case
expect "rc 130, recovery before uninstall" '[ "$rc" -eq 130 ] && before "testDismissPending" "uninstall app"'

echo "case final screenshot fails"; reset; shot=fail run_case
expect "rc nonzero without proof" '[ "$rc" -ne 0 ] && ! grep -q "verdict: PASS" <<< "$out"'

echo "case xcodegen fails"; reset; xcodegen=fail run_case
expect "rc nonzero, zero device calls" '[ "$rc" -ne 0 ] && no_device && none "xcodebuild"'

echo "case build fails"; reset; build=fail run_case
expect "rc nonzero, zero device calls" '[ "$rc" -ne 0 ] && no_device && none "test-without-building"'

echo "case build stalls"; reset; build=stall run_case
expect "aborted, zero device calls, no screenshot" '[ "$rc" -ne 0 ] && no_device && grep -q "no progress" <<< "$out"'

echo "case mismatched products"; reset; ids=mismatch run_case
expect "phone not used" '[ "$rc" -ne 0 ] && no_device && none "test-without-building" && grep -q "do not match" <<< "$out"'

echo "case misleading hosted log, zero tests"; reset; hosted=zero run_case
expect "rc nonzero despite rc 0 of xcodebuild" '[ "$rc" -ne 0 ] && ! grep -q "verdict: PASS" <<< "$out"'
expect "only verified IDs are removed" 'none "com.example.unrelated" && grep -q "uninstall app --device UDID1 com.noma4i.medialayer.probe$" "$log"'

echo "case wrong selection"; reset; hosted=wrong PROBE_ONLY="MediaLayerProbeTests/ProbeTests/test_open" run_case
expect "selected test did not pass" '[ "$rc" -ne 0 ] && before "testDismissPending" "uninstall app"'

echo "case uninstall fails"; reset; uninstall=fail run_case
expect "rc nonzero, no uninstalled claim" '[ "$rc" -ne 0 ] && ! grep -q "and uninstalled" <<< "$out" && grep -q "NOT uninstalled" <<< "$out"'

echo "case TERM during grants"; reset; grants=stall SIG=TERM WAIT="test-without-building.*testGrants" run_case
expect "rc 143, recovery before uninstall, hosted never runs" '[ "$rc" -eq 143 ] && before "testDismissPending" "uninstall app" && none "test-without-building.*-scheme MediaLayerProbe "'

echo "case prefix of the requested test"; reset; hosted=prefix PROBE_ONLY="MediaLayerProbeTests/ProbeTests/test_open" run_case
expect "testOpenOther does not satisfy test_open" '[ "$rc" -ne 0 ] && ! grep -q "verdict: PASS" <<< "$out"'

echo "case prefix of the grants test"; reset; grants=prefix run_case
expect "testGrantsExtra is no grant proof" '[ "$rc" -ne 0 ] && none "test-without-building.*-scheme MediaLayerProbe " && before "testDismissPending" "uninstall app"'

echo "case Apple log format"; reset; grants=apple hosted=apple PROBE_ONLY="MediaLayerProbeTests/ProbeTests/test_open" run_case
expect "exact Apple names pass" '[ "$rc" -eq 0 ] && grep -q "verdict: PASS" <<< "$out"'

echo "case hosted stall"; reset; hosted=hang run_case
expect "stall shot, then recovery, then uninstall, rc nonzero" '[ "$rc" -ne 0 ] && before "capture screenshot.*stall-hosted.png" "testDismissPending" && before "testDismissPending" "uninstall app"'

echo "case PROBE_RESET ok"; reset; PROBE_RESET=1 run_case
expect "rc 0 and PASS" '[ "$rc" -eq 0 ] && grep -q "verdict: PASS" <<< "$out"'
expect "only the ProbeGrants build" 'grep -q "build-for-testing.*ProbeGrants" "$log" && none "scheme MediaLayerProbe "'
expect "both tests by exact name" 'grep -q "only-testing:GrantTests/MediaResetTests/testResumesAfterReset -only-testing:GrantTests/MediaResetTests/testPausedStaysPaused -parallel-testing-enabled NO" "$log"'
expect "no grants, recovery or file copy" 'none "testGrants" && none "testDismissPending" && none "device copy"'
expect "progress lines shown" 'grep -q "PROBE_RESET launch" <<< "$out" && grep -q "PHASE reset" <<< "$out"'
expect "uninstall probe and runner, then final proof" 'grep -q "uninstall app --device UDID1 com.noma4i.medialayer.probe$" "$log" && before "granttests.xctrunner" "capture screenshot.*final.png"'

echo "case PROBE_RESET fail"; reset; PROBE_RESET=1 resetrun=fail run_case
expect "rc nonzero, no recovery" '[ "$rc" -ne 0 ] && none "testDismissPending" && grep -q "verdict: FAIL" <<< "$out"'
expect "still uninstalled with final proof" 'before "uninstall app" "capture screenshot.*final.png"'

echo "case PROBE_RESET one test passed only"; reset; PROBE_RESET=1 resetrun=one run_case
expect "rc nonzero" '[ "$rc" -ne 0 ] && ! grep -q "verdict: PASS" <<< "$out"'

echo "probe exit: $count_ok checks passed, $fails failed"
[ "$fails" -eq 0 ]
