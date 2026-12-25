#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
source "$root/scripts/build_common.sh"

artifact_cases() {
  local kind expected filenames out code failed=0
  while IFS=' ' read -r kind expected filenames; do
    code=0
    out="$(printf '{"reason":"compiler-artifact","target":{"name":"medialayer","kind":["lib","cdylib","staticlib"]},"filenames":[%s]}' "$filenames" | reported_artifact "$kind" medialayer 2>/dev/null)" || code=$?
    if { [ "$expected" = FAIL ] && [ "$code" -ne 0 ] && [ -z "$out" ]; } ||
       { [ "$expected" != FAIL ] && [ "$code" -eq 0 ] && [ "$out" = "$expected" ]; }; then
      echo "ok $kind artifact $expected"
    else
      echo "FAIL $kind artifact: rc=$code out=[$out] expected=[$expected]"
      failed=1
    fi
  done <<'CASES'
staticlib /t/libmedialayer.a "/t/libmedialayer.rlib","/t/libmedialayer.dylib","/t/libmedialayer.a"
staticlib /t/libmedialayer.a "/t/libmedialayer.a","/t/libmedialayer.rlib","/t/libmedialayer.dylib"
cdylib /t/libmedialayer.dylib "/t/libmedialayer.rlib","/t/libmedialayer.dylib","/t/libmedialayer.a"
cdylib /t/libmedialayer.so "/t/libmedialayer.a","/t/libmedialayer.rlib","/t/libmedialayer.so"
staticlib FAIL "/t/libmedialayer.rlib","/t/libmedialayer.dylib"
cdylib FAIL "/t/libmedialayer.rlib","/t/libmedialayer.a"
CASES
  return "$failed"
}
expect_green() {
  "$@" || return 1
}

check_modes() {
python3 - "$root" "$1" <<'PY'
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

root = Path(sys.argv[1])
mode_name = sys.argv[2]
cleanup = mode_name == "cleanup"
stub = '''#!/usr/bin/env python3
import json, os, pathlib, sys
p = pathlib.Path
root = p(os.environ["BUILD_TEST_ROOT"])
tool = p(sys.argv[0]).name
base = p(os.environ.get("CARGO_TARGET_DIR", str(root / "target")))
args = sys.argv[1:]
with (root / "calls").open("a") as log:
    log.write(json.dumps([tool, os.getcwd(), *args]) + "\\n")
def write(name, data="artifact"):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(data)
if tool == "uname": print(os.environ["BUILD_TEST_OS"])
elif tool in ("nproc", "sysctl"): sys.exit(9)
elif tool == "getconf": print(2)
elif tool == "cargo":
    with (root / "jobs").open("a") as log:
        log.write(os.environ.get("CARGO_BUILD_JOBS", "") + " " + os.environ.get("RUST_TEST_THREADS", "") + "\\n")
    if args[0] == "ndk":
        output = p(args[args.index("-o") + 1])
        for i, arg in enumerate(args):
            if arg == "-t": write(output / args[i + 1] / "libmedialayer.so")
    elif "--target" in args:
        artifact = base / args[args.index("--target") + 1] / "release/libmedialayer.a"
        write(artifact)
        if "--message-format=json-render-diagnostics" in args:
            print(json.dumps({"reason": "compiler-artifact", "target": {"name": "other", "kind": ["staticlib"]}, "filenames": [str(base / "other.a")]}))
            print(json.dumps({"reason": "compiler-artifact", "target": {"name": "medialayer", "kind": ["lib", "cdylib", "staticlib"]}, "filenames": [str(base / "libmedialayer.rlib"), str(artifact)]}))
    else:
        bindgen = (base / "debug") if "CARGO_TARGET_DIR" in os.environ else (root / os.environ["BUILD_TEST_LIB"]).parent
        bindgen = bindgen / "uniffi-bindgen"
        write(bindgen, p(sys.argv[0]).read_text())
        bindgen.chmod(0o755)
        if "--bin" in args and "--message-format=json-render-diagnostics" in args:
            print(json.dumps({"reason": "compiler-artifact", "package_id": "uniffi-bindgen 0.1.0", "target": {"name": "uniffi-bindgen", "kind": ["bin"]}, "executable": str(bindgen)}))
        if "--bin" not in args:
            library = os.environ["BUILD_TEST_LIB"]
            write(library)
            if "--message-format=json-render-diagnostics" in args:
                print(json.dumps({"reason": "compiler-artifact", "package_id": "other 0.1.0", "target": {"name": "other", "kind": ["lib"]}, "filenames": [str(root / "target/debug/libother.rlib")]}))
                print(json.dumps({"reason": "compiler-artifact", "package_id": "medialayer 0.1.0", "target": {"name": "medialayer", "kind": ["cdylib", "lib"]}, "filenames": [str(root / library)]}))
elif tool == "uniffi-bindgen":
    library = p(args[args.index("--library") + 1])
    if not library.is_file(): sys.exit(8)
    out = p(args[args.index("--out-dir") + 1])
    if args[args.index("--language") + 1] == "swift":
        write(out / "medialayer.swift", os.environ["BUILD_TEST_BINDING"])
        write(out / "medialayerFFI.h")
        write(out / "medialayerFFI.modulemap", 'module medialayerFFI {\\n  header "medialayerFFI.h"\\n  export *\\n}\\n')
    else: write(out / "com/noma4i/medialayer/medialayer.kt", '        Native.register(UniffiLib::class.java, findLibraryName(componentName = "medialayer"))\\n')
elif tool == "xcrun":
    command = args[2:]
    if command == ["--show-sdk-path"]: print("/sdk/" + args[1])
    elif command[0] == "swiftc":
        if not p(command[-1]).is_file(): sys.exit(6)
        include = p(command[command.index("-I") + 1])
        if not all((include / name).is_file() for name in ["module.modulemap", "medialayerFFI.h"]): sys.exit(3)
        for flag in ["-o", "-emit-module-path"]:
            write(p(command[command.index(flag) + 1]))
        # Like swiftc, the interfaces keep plain imports and omit internal ones.
        imports = "".join(line for line in p(command[-1]).read_text().splitlines(True) if line.startswith("import "))
        public = p(command[command.index("-emit-module-interface-path") + 1])
        leak = "import medialayerFFI\\n" if "BUILD_TEST_LEAK" in os.environ else ""
        write(public, imports)
        write(public.with_suffix(".private.swiftinterface"), imports + leak)
    elif command[0] == "libtool":
        output = command.index("-o") + 1
        if not all(p(item).is_file() for item in command[output + 1:]): sys.exit(5)
        write(p(command[output]))
    else: sys.exit(4)
elif tool == "xcodebuild":
    import shutil
    output = p(args[args.index("-output") + 1])
    output.mkdir(parents=True)
    for i, arg in enumerate(args):
        if arg == "-framework":
            framework = p(args[i + 1])
            if not framework.is_dir(): sys.exit(7)
            shutil.copytree(framework, output / framework.parent.name / framework.name, symlinks=True)
'''

binding = """#if canImport(medialayerFFI)
import medialayerFFI
#endif
public enum MediaState: Equatable, Hashable {
}
public
indirect enum Split {
}
public enum RecordingRefusal: Equatable, Hashable {
}
fileprivate enum Hidden {
}
extension FfiConverterRustBuffer {
    public static func lift(_ buf: RustBuffer) throws -> SwiftType {
    }
}
public struct FfiConverterTypeRecord: FfiConverterRustBuffer {
}
#if swift(>=5.8)
@_documentation(visibility: private)
#endif
public func FfiConverterTypeRecord_lift(_ buf: RustBuffer) throws -> Record {
}
#if swift(>=5.8)
@_documentation(visibility: private)
#endif
public func FfiConverterTypeRecord_lower(_ value: Record) -> RustBuffer {
}
#if swift(>=5.8)
@_documentation(visibility: private)
#endif
public func FfiConverterTypeHandle_lower(_ value: Handle) -> UInt64 {
}
"""
conformance = "extension RecordingRefusal: Error {}"
cargo_manifest = '[package]\nname = "medialayer"\nversion = "9.8.7"\n\n[dependencies]\nother = { version = "1.0.0" }\n'
slices = {
    "aarch64-apple-darwin": ("macosx", "arm64-apple-macosx14.0", "arm64-apple-macos"),
    "aarch64-apple-ios": ("iphoneos", "arm64-apple-ios17.0", "arm64-apple-ios"),
    "aarch64-apple-ios-sim": ("iphonesimulator", "arm64-apple-ios17.0-simulator", "arm64-apple-ios-simulator"),
    "aarch64-apple-tvos": ("appletvos", "arm64-apple-tvos17.0", "arm64-apple-tvos"),
    "aarch64-apple-tvos-sim": ("appletvsimulator", "arm64-apple-tvos17.0-simulator", "arm64-apple-tvos-simulator"),
}
rejected = {
    "frozen": ("@frozen " + binding, cargo_manifest, "already has @frozen"),
    "conformance": (binding + conformance + "\n", cargo_manifest, "already has the error conformance"),
    "refusal": (binding.replace("enum RecordingRefusal", "enum Other"), cargo_manifest, "no RecordingRefusal"),
    "state": (binding.replace("enum MediaState", "enum Other"), cargo_manifest, "MediaState is not frozen"),
    "import": (binding.replace("#if canImport(medialayerFFI)\n", ""), cargo_manifest, "found 0 FFI import blocks"),
    "helpers": (binding.replace("public func FfiConverterTypeRecord_", "public func Other_"), cargo_manifest, "no RustBuffer helpers"),
    "exposed": (binding + "public func leak(_ status: RustCallStatus) {\n}\n", cargo_manifest, "exposes a C type"),
    "leak": (binding, cargo_manifest, "Swift interface imports medialayerFFI"),
    "version": (binding,'[package]\nname = "medialayer"\n\n[dependencies]\nversion = "1.0.0"\n', "no package version"),
}

import json
ios = {
    "--device": ["aarch64-apple-ios"],
    "--check": ["aarch64-apple-darwin", "aarch64-apple-ios-sim", "aarch64-apple-tvos-sim"],
    "--ios": ["aarch64-apple-ios", "aarch64-apple-ios-sim"],
    "": ["aarch64-apple-darwin", "aarch64-apple-ios", "aarch64-apple-ios-sim", "aarch64-apple-tvos", "aarch64-apple-tvos-sim"],
}
android = {
    "--release": ["arm64-v8a", "armeabi-v7a"],
    "--abis": ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"],
    "--host": [],
    "": ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"],
}
failed = []
if mode_name == "rejected":
    for name, (bad_binding, bad_manifest, message) in rejected.items():
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory).resolve()
            shutil.copytree(root / "scripts", work / "scripts")
            (work / "scripts/swift_cancellation.py").write_text("")
            (work / "core").mkdir()
            (work / "core/Cargo.toml").write_text(bad_manifest)
            (work / "bin").mkdir()
            for tool in ["cargo", "uname", "sysctl", "nproc", "getconf", "xcodebuild", "xcrun"]:
                path = work / "bin" / tool
                path.write_text(stub)
                path.chmod(0o755)
            env = dict(os.environ, PATH=f"{work}/bin:{os.environ['PATH']}", BUILD_TEST_ROOT=str(work),
                       BUILD_TEST_OS="Darwin", BUILD_TEST_LIB="target/debug/libmedialayer.dylib",
                       BUILD_TEST_BINDING=bad_binding)
            env.pop("CARGO_TARGET_DIR", None)
            if name == "leak": env["BUILD_TEST_LEAK"] = "1"
            result = subprocess.run(["bash", str(work / "scripts/build_ios.sh")], cwd=work, env=env, capture_output=True, text=True)
            if result.returncode != 0 and message in result.stderr and not (work / "MediaLayer/MediaLayerFFI.xcframework").exists():
                print(f"ok rejected bridge input {name}")
            else:
                failed.append(name)
                print(f"FAIL rejected bridge input {name}: rc={result.returncode} {result.stderr}")
    sys.exit(bool(failed))
cases = {
    "cleanup":[("kotlin", {"--release": android["--release"]}, "Linux", None, None)],
    "targetdir": [("ios", {"--ios": ios["--ios"]}, "Darwin", "elsewhere", None)],
    "targets": [
        ("ios", ios, "Darwin", None, None),
        ("kotlin", android, "Linux", None, None),
        ("kotlin", {"--host": []}, "Darwin", None, None),
        ("kotlin", {"--host": []}, "Darwin", None, "target/aarch64-apple-darwin/debug/libmedialayer.dylib"),
        ("kotlin", {"--host": []}, "MINGW64_NT", None, "target/x86_64-pc-windows-msvc/debug/medialayer.dll"),
    ],
}[mode_name]
for platform, modes, host_os, target_dir, custom_library in cases:
    for mode, targets in modes.items():
        library = custom_library or "target/debug/libmedialayer." + ("dylib" if host_os == "Darwin" else "so")
        label = f"{platform} {mode or 'default'} {host_os} {library}" + (f" target dir {target_dir}" if target_dir else "")
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory).resolve()
            shutil.copytree(root / "scripts", work / "scripts")
            script = work / "scripts" / f"build_{platform}.sh"
            (work / "scripts/swift_cancellation.py").write_text("")
            (work / "core").mkdir()
            (work / "core/Cargo.toml").write_text(cargo_manifest)
            (work / "bin").mkdir()
            (work / "kotlin").mkdir()
            for tool in ["cargo", "uname", "sysctl", "nproc", "getconf", "xcodebuild", "xcrun"]:
                path = work / "bin" / tool
                path.write_text(stub)
                path.chmod(0o755)
            for name in ["build_heic.sh", "build_heic_pixels.sh"]:
                path = work / "scripts" / name
                path.write_text(stub)
                path.chmod(0o755)
            jni = work / "kotlin/src/main/jniLibs"
            if cleanup:
                for abi in android["--abis"]:
                    (jni / abi).mkdir(parents=True)
                    (jni / abi / "libmedialayer.so").write_text("stale")
            env = dict(os.environ, PATH=f"{work}/bin:{os.environ['PATH']}",
                       BUILD_TEST_ROOT=str(work), BUILD_TEST_OS=host_os, BUILD_TEST_LIB=library,
                       ANDROID_NDK_HOME=str(work), BUILD_TEST_BINDING=binding)
            env.pop("CARGO_TARGET_DIR", None)
            if target_dir: env["CARGO_TARGET_DIR"] = str(work / target_dir)
            env.pop("CARGO_BUILD_JOBS", None)
            env.pop("RUST_TEST_THREADS", None)
            result = subprocess.run(["bash", str(script), *([mode] if mode else [])], cwd=work, env=env, capture_output=True, text=True)
            try:
                assert result.returncode == 0, result.stderr
                if cleanup:
                    assert sorted(path.name for path in jni.iterdir()) == sorted(targets)
                    assert all((jni / abi / "libmedialayer.so").read_text() == "artifact" for abi in targets)
                    print("ok release replaces ARM libraries and removes x86 libraries")
                    continue
                calls = [json.loads(line) for line in (work / "calls").read_text().splitlines()]
                assert not any(call[0] in ("sysctl", "nproc") for call in calls), calls
                assert set((work / "jobs").read_text().splitlines()) == {"2 2"}, (work / "jobs").read_text()
                builds = [call[2:] for call in calls if call[0] == "cargo"]
                generators = [call[2:] for call in calls if call[0] == "uniffi-bindgen"]
                if platform == "ios":
                    assert all(call[1] == str(work / "core") for call in calls if call[0] == "uniffi-bindgen"), calls
                    actual = [call[call.index("--target") + 1] for call in builds if "--target" in call]
                    assert actual == targets, actual
                    assert all("--release" in call for call in builds if "--target" in call)
                    assert all(call[call.index("--manifest-path") + 1] == str(work / "core/Cargo.toml") for call in builds if "--target" in call), builds
                    host = [call for call in builds if "--target" not in call]
                    assert len(host) == 1 and "--bin" in host[0], host
                    assert str(work / "bindgen/Cargo.toml") in host[0], host
                    assert len(generators) == 1 and generators[0][generators[0].index("--library") + 1].endswith(f"/{targets[0]}/release/libmedialayer.a"), generators
                    xcrun = [call[2:] for call in calls if call[0] == "xcrun"]
                    archives = [call for call in xcrun if call[2] == "libtool"]
                    libraries = [call[-1] for call in archives]
                    built = work / (target_dir or "target")
                    assert libraries == [str(built / f"{target}/release/libmedialayer.a") for target in targets], libraries
                    assert generators[0][generators[0].index("--library") + 1] == libraries[0], generators

                    bridge = work / "target/ios-build"
                    assert (bridge / "swift/medialayer.swift").read_text() == binding
                    copy = (bridge / "bridge/medialayer.swift").read_text()
                    assert copy.count("@frozen public") == 3 and "fileprivate enum Hidden" in copy, copy
                    assert copy.splitlines().count(conformance) == 1, copy
                    assert copy.splitlines().count("internal import medialayerFFI") == 1 and "canImport" not in copy, copy
                    for declaration in ["internal func FfiConverterTypeRecord_lift(", "internal func FfiConverterTypeRecord_lower(",
                                        "public func FfiConverterTypeHandle_lower(", "    public static func lift(_ buf: RustBuffer)",
                                        "public struct FfiConverterTypeRecord"]:
                        assert declaration in copy, (declaration, copy)
                    include = bridge / "bridge/include"
                    assert sorted(path.name for path in include.iterdir()) == ["medialayerFFI.h", "module.modulemap"]
                    assert (include / "module.modulemap").read_text() == (bridge / "swift/medialayerFFI.modulemap").read_text()
                    assert not (work / "MediaLayer/Sources").exists()

                    compiles = [call for call in xcrun if call[2] == "swiftc"]
                    assert [call[1] for call in compiles] == [slices[target][0] for target in targets], compiles
                    for call, target in zip(compiles, targets):
                        assert call[call.index("-target") + 1] == slices[target][1], call
                        assert call[call.index("-module-name") + 1] == "MediaLayerBridge", call
                        assert call[-1] == str(bridge / "bridge/medialayer.swift"), call
                        for flag in ["-O", "-whole-module-optimization", "-enable-library-evolution"]:
                            assert flag in call, (flag, call)
                        assert "-import-underlying-module" not in call, call
                        assert call[call.index("-I") + 1] == str(bridge / "bridge/include"), call
                        assert not {"-suppress-warnings", "-no-warnings", "-w"} & set(call), call

                    packaging = [call[2:] for call in calls if call[0] == "xcodebuild"]
                    assert len(packaging) == 1 and "-library" not in packaging[0], packaging
                    frameworks = [packaging[0][i + 1] for i, arg in enumerate(packaging[0]) if arg == "-framework"]
                    assert frameworks == [str(bridge / f"slices/{target}/MediaLayerBridge.framework") for target in targets], frameworks

                    output = work / "MediaLayer/MediaLayerFFI.xcframework"
                    assert not list(output.rglob("*.swift"))
                    for target in targets:
                        framework = output / target / "MediaLayerBridge.framework"
                        mac = target == "aarch64-apple-darwin"
                        assert (framework / "Versions/Current").is_symlink() == mac, framework
                        plist = framework / ("Resources/Info.plist" if mac else "Info.plist")
                        assert "<key>CFBundleShortVersionString</key><string>9.8.7</string>" in plist.read_text()
                        assert (framework / f"Modules/MediaLayerBridge.swiftmodule/{slices[target][2]}.swiftinterface").is_file()
                        assert (framework / "MediaLayerBridge").is_file(), framework
                        assert not (framework / "Headers").exists() and not list(framework.rglob("*.h")) and not list(framework.rglob("*.modulemap")), framework
                else:
                    assert all(call[1] == str(work / "core") for call in calls if call[0] == "uniffi-bindgen" or call[0] == "cargo" and len(call) > 2 and call[2] == "ndk"), calls
                    core_builds = [call for call in builds if call[0] != "ndk" and "--bin" not in call]
                    assert all(call[call.index("--manifest-path") + 1] == str(work / "core/Cargo.toml") for call in core_builds), core_builds
                    ndk = [call for call in builds if call[0] == "ndk"]
                    actual = [call[i + 1] for call in ndk for i, arg in enumerate(call) if arg == "-t"]
                    assert actual == targets, actual
                    decoders = [[call[0], call[2:]] for call in calls if call[0].startswith("build_heic")]
                    assert decoders == ([["build_heic.sh", targets], ["build_heic_pixels.sh", targets]] if targets else []), decoders
                    host = [call for call in builds if call[0] != "ndk"]
                    assert len(host) == (0 if mode == "--abis" else 1 if mode == "--release" else 2), host
                    assert len(generators) == (0 if mode == "--abis" else 1), generators
                    if mode == "--release":
                        assert "--bin" in host[0], host
                        assert str(work / "bindgen/Cargo.toml") in host[0], host
                        assert generators[0][generators[0].index("--library") + 1] == str(jni / "arm64-v8a/libmedialayer.so"), generators
                    elif generators:
                        assert (work / "kotlin/host-library.path").read_text().strip() == str(work / library).rsplit("/", 1)[0], (work / "kotlin/host-library.path").read_text()
                        assert generators[0][generators[0].index("--library") + 1] == str(work / library), generators
                print(f"ok {label}")
            except (AssertionError, IndexError, OSError) as error:
                failed.append(label)
                print(f"FAIL {label}: {error}")
sys.exit(bool(failed))
PY
}

targets_with_ambient_target_dir() {
  local outer file status=0
  outer="$(mktemp -d)"
  for file in aarch64-apple-{ios,ios-sim,tvos,tvos-sim,darwin}/release/libmedialayer.a debug/uniffi-bindgen; do
    mkdir -p "$outer/$(dirname "$file")"
    printf sentinel > "$outer/$file"
  done
  CARGO_TARGET_DIR="$outer" check_modes targets || status=$?
  for file in aarch64-apple-{ios,ios-sim,tvos,tvos-sim,darwin}/release/libmedialayer.a debug/uniffi-bindgen; do
    [ "$(cat "$outer/$file")" = sentinel ] || { echo "FAIL ambient CARGO_TARGET_DIR overwritten: $file"; status=1; }
  done
  rm -rf "$outer"
  return "$status"
}

inv_build_01_selected_targets_and_bindings() {
  expect_green targets_with_ambient_target_dir
}

inv_build_02_release_removes_stale_x86_libraries() {
  expect_green check_modes cleanup
}

bounded_step_jobs() {
  local work out
  work="$(mktemp -d)"
  mkdir "$work/bin"
  printf '#!/bin/sh\nexit 9\n' > "$work/bin/sysctl"
  cp "$work/bin/sysctl" "$work/bin/nproc"
  printf '#!/bin/sh\n[ "$1" = _NPROCESSORS_ONLN ] && echo 2\n' > "$work/bin/getconf"
  chmod +x "$work/bin"/*
  out="$(env -u CARGO_BUILD_JOBS -u RUST_TEST_THREADS PATH="$work/bin:$PATH" bash "$root/scripts/check_bounded.sh" 10 jobs sh -c 'echo "$CARGO_BUILD_JOBS $RUST_TEST_THREADS"')"
  rm -rf "$work"
  [ "$out" = "2 2" ] || { echo "FAIL bounded step jobs: [$out]"; return 1; }
  echo "ok bounded step jobs"
}

inv_build_03_bounded_step_gets_the_cpu_count_from_one_portable_call() {
  expect_green bounded_step_jobs
}

inv_build_04_ios_artifacts_follow_the_cargo_target_dir() {
  expect_green check_modes targetdir
}

artifact_cases
check_modes rejected
inv_build_01_selected_targets_and_bindings
inv_build_02_release_removes_stale_x86_libraries
inv_build_04_ios_artifacts_follow_the_cargo_target_dir
inv_build_03_bounded_step_gets_the_cpu_count_from_one_portable_call
bash "$root/scripts/check_release_modes.sh"
