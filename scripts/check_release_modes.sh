#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"

inv_api_75_capture_api_outside_media_layer_ui() {
  local copy output
  copy="$(mktemp -d)"
  mkdir -p "$copy/scripts" "$copy/MediaLayer"
  cp "$root/scripts/release_manifest.py" "$copy/scripts/"
  cp "$root/MediaLayer/Package.swift" "$copy/MediaLayer/"
  cp -R "$root/MediaLayer/Sources" "$copy/MediaLayer/"
  mkdir -p "$copy/MediaLayer/Sources/MediaLayerUI/Nested"
  printf 'import AVFoundation\nlet probe = AVCaptureDevice.self\n' > "$copy/MediaLayer/Sources/MediaLayerUI/Nested/Probe.swift"
  if output="$(python3 -B "$copy/scripts/release_manifest.py" check 2>&1)" || [[ $output != *"Nested/Probe.swift references AVCapture"* ]]; then
    rm -rf "$copy"
    echo "release manifest check accepted AVCapture in MediaLayerUI: $output" >&2
    return 1
  fi
  rm -rf "$copy"
  echo "ok release manifest check refuses AVCapture in MediaLayerUI"
}
inv_api_75_capture_api_outside_media_layer_ui

python3 - "$root" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

source = Path(__import__("sys").argv[1])
script = source / "scripts/release.sh"
failed = []

def check_android_build_arguments():
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "scripts").mkdir()
        shutil.copy2(source / "scripts/release_android.sh", root / "scripts/release_android.sh")
        (root / "scripts/release_evidence.py").write_text('print("tree")\n')
        (root / "scripts/build_kotlin.sh").write_text('#!/bin/bash\nprintf "%s\\n" "$#" "$@" > "$(dirname "$0")/arguments"\nexit 73\n')
        result = subprocess.run(["bash", str(root / "scripts/release_android.sh"), "3.26.2", str(root / "out")], capture_output=True, text=True)
        assert result.returncode == 73, f"build stub was not reached: {result.stderr}"
        assert (root / "scripts/arguments").read_text() == "0\n", "Android build must regenerate bindings"
        print("ok Android distribution regenerates bindings")

SLICES = (
    ("device", "ios-arm64", "", "arm64-apple-ios"),
    ("simulator", "ios-arm64-simulator", "", "arm64-apple-ios-simulator"),
    ("macOS", "macos-arm64", "Versions/A/", "arm64-apple-macos"),
    ("tvOS device", "tvos-arm64", "", "arm64-apple-tvos"),
    ("tvOS simulator", "tvos-arm64-simulator", "", "arm64-apple-tvos-simulator"),
)

BUILD_IOS_STUB = """#!/bin/bash
set -euo pipefail
xc=MediaLayer/MediaLayerFFI.xcframework
rm -rf "$xc"
mkdir -p "$xc" target/ios-build/swift
printf bridge > target/ios-build/swift/medialayer.swift
for spec in ios-arm64:arm64-apple-ios ios-arm64-simulator:arm64-apple-ios-simulator macos-arm64:arm64-apple-macos tvos-arm64:arm64-apple-tvos tvos-arm64-simulator:arm64-apple-tvos-simulator; do
  framework="$xc/${spec%%:*}/MediaLayerBridge.framework"
  content="$framework"
  mkdir -p "$framework"
  if [ "${spec%%:*}" = macos-arm64 ]; then
    content="$framework/Versions/A"
    mkdir -p "$content"
    ln -s A "$framework/Versions/Current"
    ln -s Versions/Current/MediaLayerBridge "$framework/MediaLayerBridge"
    ln -s Versions/Current/Modules "$framework/Modules"
  fi
  mkdir -p "$content/Modules/MediaLayerBridge.swiftmodule"
  printf binary > "$content/MediaLayerBridge"
  printf interface > "$content/Modules/MediaLayerBridge.swiftmodule/${spec##*:}.swiftinterface"
done
cat > "$xc/Info.plist" <<'PLIST'
<?xml version="1.0"?><plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>ios-arm64</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>ios</string></dict><dict><key>LibraryIdentifier</key><string>ios-arm64-simulator</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>ios</string><key>SupportedPlatformVariant</key><string>simulator</string></dict><dict><key>LibraryIdentifier</key><string>macos-arm64</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>macos</string></dict><dict><key>LibraryIdentifier</key><string>tvos-arm64</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>tvos</string></dict><dict><key>LibraryIdentifier</key><string>tvos-arm64-simulator</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>tvos</string><key>SupportedPlatformVariant</key><string>simulator</string></dict></array></dict></plist>
PLIST
"""

def check_missing_slice_files(root, command, env):
    xcframework = root / "MediaLayer/MediaLayerFFI.xcframework"
    for label, identifier, versioned, interface in SLICES:
        content = xcframework / identifier / "MediaLayerBridge.framework" / versioned
        for kind, path in (("library", content / "MediaLayerBridge"), ("Swift interface", content / f"Modules/MediaLayerBridge.swiftmodule/{interface}.swiftinterface")):
            hidden = root / "hidden-slice-file"
            path.rename(hidden)
            refused = subprocess.run(command, cwd="/", env=env, capture_output=True, text=True)
            hidden.rename(path)
            if refused.returncode == 0 or f"missing the {label} {kind}" not in refused.stderr:
                raise AssertionError(f"release accepted a missing {label} {kind}: {refused.stderr}")
    for label, identifier in (("tvOS device", "tvos-arm64"), ("tvOS simulator", "tvos-arm64-simulator")):
        refused = subprocess.run(command, cwd="/", env=dict(env, TEST_OMIT_SLICE=identifier), capture_output=True, text=True)
        if refused.returncode == 0 or f"missing the {label} slice" not in refused.stderr:
            raise AssertionError(f"release accepted an archive without the {label} slice: {refused.stderr}")
    print("ok release requires a library and a Swift interface in every slice")

def check_source_binding_untracked(root, command, env):
    dirty = subprocess.run(command, cwd="/", env=dict(env, TEST_DIRTY_BINDING="1"), capture_output=True, text=True)
    if dirty.returncode == 0 or "working tree is not clean" not in dirty.stderr:
        raise AssertionError(f"release ignored a changed source binding: {dirty.stderr}")
    resumed = subprocess.run(command, cwd="/", env=dict(env, TEST_PACKAGE_FILES="Package.swift"), capture_output=True, text=True)
    if resumed.returncode:
        raise AssertionError(f"resume of a manifest-only package commit failed: {resumed.stderr}")
    tracked = subprocess.run(command, cwd="/", env=dict(env, TEST_PACKAGE_FILES="MediaLayer/Sources/MediaLayer/medialayer.swift\nPackage.swift"), capture_output=True, text=True)
    if tracked.returncode == 0 or "unexpected changes" not in tracked.stderr:
        raise AssertionError(f"resume accepted a package commit with the source binding: {tracked.stderr}")
    print("ok release neither ignores nor resumes a tracked source binding")

def check_stale_source_binding(root, android, env, event_file):
    stale = root / "MediaLayer/Sources/MediaLayer/medialayer.swift"
    stale.write_text("stale source binding")
    for mode in (["--prepare"], ["--publish", "--report", "checks.json"]):
        before = event_file.read_text() if event_file.exists() else ""
        refused = subprocess.run(["bash", str(root / "scripts/release.sh"), "3.26.2", *mode, "--android", str(android)], cwd="/", env=env, capture_output=True, text=True)
        events = (event_file.read_text() if event_file.exists() else "")[len(before):]
        if refused.returncode == 0 or "stale source binding" not in refused.stderr:
            raise AssertionError(f"release {mode[0]} accepted a stale source binding: {refused.stderr}")
        if events or (root / "target/release-3.26.2").exists() or (root / "MediaLayer/MediaLayerFFI.xcframework").exists():
            raise AssertionError(f"release {mode[0]} worked before it refused the stale source binding: {events}")
    stale.unlink()
    print("ok release refuses a stale source binding before prepare and publish")

def run_case(publish):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "scripts").mkdir()
        shutil.copy2(script, root / "scripts/release.sh")
        shutil.copy2(source / "scripts/release_manifest.py", root / "scripts/release_manifest.py")
        (root / "MediaLayer").mkdir(exist_ok=True)
        shutil.copy2(source / "MediaLayer/Package.swift", root / "MediaLayer/Package.swift")
        (root / "scripts/release_evidence.py").write_text('import pathlib, sys\nif sys.argv[1] == "tree": print("tree")\nif sys.argv[1] == "stage": (pathlib.Path(sys.argv[2]) / "source-evidence.json").write_text("{}")\n')
        (root / "scripts/release.sh").chmod(0o755)
        for name in ("check_docs.sh", "check_zoo.sh"):
            (root / "scripts" / name).write_text("#!/bin/sh\nexit 0\n")
        (root / "scripts/build_ios.sh").write_text(BUILD_IOS_STUB)
        (root / "scripts/build_ios.sh").chmod(0o755)
        (root / "MediaLayer/Sources/MediaLayer").mkdir(parents=True)
        (root / "MediaLayer/Sources/MediaLayer/Media.swift").write_text("public struct Media {}\n")
        (root / "MediaLayer/Sources/MediaLayerUI").mkdir(parents=True)
        (root / "MediaLayer/Sources/MediaLayerTesting").mkdir(parents=True)
        (root / "MediaLayer/Sources/MediaLayerCapture").mkdir(parents=True)
        (root / "MediaLayer/Sources/MediaLayerCapture/MediaLayerCapture.swift").write_text("public struct MediaLayerCapture {}\n")
        (root / "MediaLayer/Sources/MediaLayerUI/MediaLayerUI.swift").write_text("public struct MediaLayerUI {}\n")
        (root / "MediaLayer/Sources/MediaLayerTesting/MediaLayerTesting.swift").write_text("public struct MediaLayerTesting {}\n")
        (root / "core").mkdir()
        (root / "gen").mkdir()
        (root / "core/Cargo.toml").write_text('[package]\nname = "medialayer"\nversion = "3.26.2"\n')
        (root / "gen/Cargo.toml").write_text('[package]\nname = "medialayer-gen"\nversion = "3.26.2"\n')
        (root / "CHANGELOG.md").write_text('## 3.26.2 - 2026-10-27\n\n### Fixed\n- Release check.\n\n## Unreleased\n')
        (root / "target/bin").mkdir(parents=True)
        android = root / "android-result"
        archive_root = android / "maven/com/noma4i/medialayer/3.26.2"
        ui_root = android / "maven/com/noma4i/medialayer-ui/3.26.2"
        testing_root = android / "maven/com/noma4i/medialayer-testing/3.26.2"
        archive_root.mkdir(parents=True)
        ui_root.mkdir(parents=True)
        testing_root.mkdir(parents=True)
        notice = root / "kotlin/src/main/assets/medialayer/ffmpeg/NOTICE.txt"
        notice.parent.mkdir(parents=True)
        notice.write_text("artifact")
        (root / "scripts/build_heic.sh").write_text(f"digest={hashlib.sha256(b'artifact').hexdigest()}\n")
        recipe = (root / "scripts/build_heic.sh").read_bytes()
        abis = ("arm64-v8a", "armeabi-v7a", "x86_64", "x86")
        libraries = [f"{abi}/{name}.so" for abi in abis for name in ("libmedialayer", "libavformat", "libavcodec", "libavutil", "libmlheic")]
        licences = ("COPYING.LGPLv2.1", "COPYING.GPLv2", "NOTICE.txt")
        with zipfile.ZipFile(android / "medialayer-android.zip", "w") as archive:
            for name in [f"src/main/jniLibs/{library}" for library in libraries] + ["src/main/kotlin/com/noma4i/medialayer/medialayer.kt", "ffmpeg/target/heic/ffmpeg-8.0.4.tar.xz"] + [f"ffmpeg/{name}" for name in licences]:
                archive.writestr(name, "artifact")
            archive.writestr("ffmpeg/scripts/build_heic.sh", recipe)
        for directory, name, pom in ((archive_root, "medialayer", "<project/>"), (ui_root, "medialayer-ui", "<dependency><artifactId>medialayer</artifactId></dependency>"), (testing_root, "medialayer-testing", "<dependency><artifactId>medialayer</artifactId></dependency>")):
            with zipfile.ZipFile(directory / f"{name}-3.26.2.aar", "w") as aar:
                aar.writestr("classes.jar", "jar")
                if name == "medialayer":
                    for entry in [f"jni/{library}" for library in libraries] + [f"assets/medialayer/ffmpeg/{text}" for text in licences]:
                        aar.writestr(entry, "artifact")
                    aar.writestr("assets/medialayer/ffmpeg/build_heic.sh", recipe)
            (directory / f"{name}-3.26.2.pom").write_text(pom)
            (directory / f"{name}-3.26.2.module").write_text("{}")
        event_file = root / "events"
        env = dict(os.environ, PATH=f"{root}/target/bin:{os.environ['PATH']}", TEST_ROOT=str(root), TEST_EVENTS=str(event_file))
        stubs = {
            "git": '''#!/usr/bin/env python3
import os, pathlib, shutil, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("git " + " ".join(a) + "\\n")
root=pathlib.Path(os.environ["TEST_ROOT"])
if a[:2]==["-C", str(root/"maven-branch")]:
 b=a[2:]
 if b[:2]==["init","-b"]: pathlib.Path(b[-1]).mkdir(exist_ok=True)
 elif b[:2]==["diff","--cached"]: sys.exit(1)
 elif b[:2]==["remote","get-url"]: print("https://example.invalid/medialayer.git")
elif a[:2]==["remote","get-url"]: print("https://example.invalid/medialayer.git")
elif a[:2]==["ls-remote","--heads"]: pass
if a[0]=="add":
 with open(root/"staged", "a") as f: f.write(a[-1] + "\\n")
elif a[:3]==["commit", "-m", "Package release 3.26.2"]:
 for name in (root/"staged").read_text().splitlines():
  dest=root/"committed"/name
  dest.parent.mkdir(parents=True, exist_ok=True)
  shutil.copy2(root/name, dest)
package_files=os.environ.get("TEST_PACKAGE_FILES")
if a[:2]==["status","--porcelain"]:
 if os.environ.get("TEST_DIRTY_BINDING") and not any("medialayer.swift" in x for x in a): print(" M MediaLayer/Sources/MediaLayer/medialayer.swift")
elif a[:2]==["branch","--show-current"]: print("master")
elif a[:2]==["describe","--tags"]: print("3.26.1")
elif a[:2]==["log","--format=%s"]: print("Package release 3.26.2\\nRelease 3.26.2" if package_files else "Release 3.26.2")
elif a[:2]==["log","-1"]: print("Package release 3.26.2" if package_files else "Release 3.26.2")
elif a[:2]==["diff","--name-only"]: print(package_files)
elif a[0]=="show": sys.stdout.write((root/"committed"/a[1].split(":",1)[1]).read_text())
if a[:2]==["-C", str(root/"maven-branch")]:
 b=a[2:]
 if b[:2]==["commit","-m"] or b[:2]==["push","-u"]: pass
''',
            "cargo": '''#!/usr/bin/env python3
import os, pathlib, shutil, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("cargo " + " ".join(a) + "\\n")
t=a[a.index("--target")+1]
p=pathlib.Path("target")/t/"release/medialayer-gen"
p.parent.mkdir(parents=True,exist_ok=True); p.write_text(t)
''',
            "lipo": '''#!/usr/bin/env python3
import os, pathlib, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("lipo " + " ".join(a) + "\\n")
if a[0]=="-create": pathlib.Path(a[a.index("-output")+1]).write_text("universal")
elif a[0]=="-archs":
 p=a[-1]
 print("arm64 x86_64" if "universal" in p else "arm64")
''',
            "zip": '''#!/usr/bin/env python3
import os, pathlib, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("zip\\n")
if "y" not in a[0]: sys.exit("zip does not preserve framework symlinks")
pathlib.Path(a[-2]).write_text("archive")
''',
            "unzip": '''#!/usr/bin/env python3
import os, pathlib, shutil, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("unzip " + " ".join(a) + "\\n")
if "-Z1" in a:
 if a[-1].endswith("classes.jar"): print("com/noma4i/medialayer/Media.class")
 else: print("\\n".join("MediaLayerFFI.xcframework/"+n for n in ("Info.plist","ios-arm64/MediaLayerBridge.framework/MediaLayerBridge","ios-arm64-simulator/MediaLayerBridge.framework/MediaLayerBridge","macos-arm64/MediaLayerBridge.framework/Versions/A/MediaLayerBridge","tvos-arm64/MediaLayerBridge.framework/MediaLayerBridge","tvos-arm64-simulator/MediaLayerBridge.framework/MediaLayerBridge") if not (os.environ.get("TEST_OMIT_SLICE") and n.startswith(os.environ["TEST_OMIT_SLICE"]+"/"))))
elif "-d" in a:
 d=pathlib.Path(a[a.index("-d")+1])
 shutil.copytree(pathlib.Path(os.environ["TEST_ROOT"])/"MediaLayer/MediaLayerFFI.xcframework", d/"MediaLayerFFI.xcframework", symlinks=True)
elif a[0]=="-q":
 import zipfile
 if a[-1].endswith(".aar"): pathlib.Path("classes.jar").write_text("jar")
 with zipfile.ZipFile(a[-1]) as packed:
  for n in packed.namelist():
   if n=="classes.jar": continue
   p=pathlib.Path(n); p.parent.mkdir(parents=True,exist_ok=True); p.write_bytes(packed.read(n))
''',
            "swift": '''#!/usr/bin/env python3
import hashlib, os, pathlib, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("swift " + " ".join(a) + "\\n")
if a[0:2]==["package","compute-checksum"]: print(hashlib.sha256(pathlib.Path(a[-1]).read_bytes()).hexdigest())
else: print("{}")
''',
            "gh": '''#!/usr/bin/env python3
import os, pathlib, shutil, sys
a=sys.argv[1:]
with open(os.environ["TEST_EVENTS"],"a") as f: f.write("gh " + " ".join(a) + "\\n")
if a[:2]==["release","view"] and "--json" not in a: sys.exit(1)
if a[:2]==["release","view"]: print("MediaLayerFFI.xcframework.zip\\nmedialayer.swift\\nmedialayer-android.zip\\nmedialayer-gen-macos-universal")
if a[:2]==["release","download"]:
 d=pathlib.Path(a[a.index("--dir")+1]); d.mkdir(exist_ok=True)
 stage=pathlib.Path(os.environ["TEST_ROOT"])/"target/release-3.26.2"
 for n in ("MediaLayerFFI.xcframework.zip","medialayer.swift","medialayer-android.zip","medialayer-gen-macos-universal"): shutil.copy2(stage/n,d/n)
''',
        }
        for name, text in stubs.items():
            path = root / "target/bin" / name
            path.write_text(text)
            path.chmod(0o755)
        if not publish:
            hidden = root / "testing-hidden"
            shutil.move(str(android / "maven/com/noma4i/medialayer-testing"), str(hidden))
            refused = subprocess.run(["bash", str(root / "scripts/release.sh"), "3.26.2", "--android", str(android), "--report", "checks.json"], cwd="/", env=env, capture_output=True, text=True)
            shutil.move(str(hidden), str(android / "maven/com/noma4i/medialayer-testing"))
            if refused.returncode == 0 or "medialayer-testing" not in refused.stderr:
                raise AssertionError("release accepted a stage without medialayer-testing")
        missing = subprocess.run(["bash", str(root / "scripts/release.sh"), "3.26.2"], cwd="/", env=env, capture_output=True, text=True)
        if missing.returncode == 0 or "usage:" not in missing.stderr:
            raise AssertionError("release accepted a missing --android argument")
        if event_file.exists() and "gh " in event_file.read_text():
            raise AssertionError("gh ran without Android artifacts")
        check_stale_source_binding(root, android, env, event_file)
        prepared = subprocess.run(["bash", str(root / "scripts/release.sh"), "3.26.2", "--prepare", "--android", str(android)], cwd="/", env=env, capture_output=True, text=True)
        if prepared.returncode:
            raise AssertionError(f"prepare failed: {prepared.stderr}")
        if (root / "target/release-3.26.2/medialayer.swift").read_text() != "bridge":
            raise AssertionError("standalone Swift binding is not the generated one")
        if not publish:
            check_missing_slice_files(root, ["bash", str(root / "scripts/release.sh"), "3.26.2", "--android", str(android), "--report", "checks.json"], env)
        cmd =["bash", str(root / "scripts/release.sh"), "3.26.2"] + (["--publish"] if publish else []) + ["--android", str(android), "--report", "checks.json"]
        result = subprocess.run(cmd, cwd="/", env=env, capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(f"rc={result.returncode}\nstdout={result.stdout}\nstderr={result.stderr}")
        output = result.stdout
        events = event_file.read_text().splitlines()
        if publish:
            manifest = (root / "committed/Package.swift").read_text()
            if (root / "staged").read_text().splitlines() != ["Package.swift"]:
                raise AssertionError("package commit must contain Package.swift only")
            sequence = [next(i for i, e in enumerate(events) if e.startswith(prefix)) for prefix in ("git commit ", "git tag ", "git push origin master", "git push origin 3.26.2")]
            sequence.append(next(i for i, e in enumerate(events) if e.startswith("git -C ") and e.endswith("push -u origin maven")))
            sequence.append(next(i for i, e in enumerate(events) if e.startswith("gh release create ")))
            if "git tag 3.26.2" not in events:
                raise AssertionError(f"release tag must be lightweight: {[e for e in events if e.startswith('git tag')]}")
            if sequence != sorted(sequence):
                raise AssertionError(f"publication order is wrong: {sequence}")
            android_check = next(i for i, e in enumerate(events) if e.startswith("unzip -q ") and e.endswith("medialayer-android.zip"))
            if android_check >= sequence[0]:
                raise AssertionError("Android artifacts were checked after the package commit")
            gh_index = next(i for i, e in enumerate(events) if e.startswith("gh "))
            last_archive_check = max(i for i, e in enumerate(events) if e.startswith("lipo "))
            if gh_index <= last_archive_check:
                raise AssertionError("gh ran before archive architecture checks")
            print("ok release publish order follows archive checks")
            check_source_binding_untracked(root, cmd, env)
        else:
            manifest = output
            if any(e.startswith("gh ") or e.startswith("git commit ") or e.startswith("git tag ") or e.startswith("git push ") for e in events):
                raise AssertionError("dry run published or mutated git")
            print("ok release dry run prints package URL and checksum")
        if "https://github.com/noma4i/medialayer/releases/download/3.26.2/MediaLayerFFI.xcframework.zip" not in manifest:
            raise AssertionError("generated package URL missing")
        if "checksum: \"" + hashlib.sha256(b"archive").hexdigest() not in manifest:
            raise AssertionError("generated package checksum missing")

def check_lightweight_tag_clone():
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@e", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@e")
        def git(*args, cwd=None):
            return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, env=env)
        remote = root / "remote.git"
        git("init", "--bare", str(remote))
        work = root / "work"
        git("init", "-b", "master", str(work))
        (work / "file").write_text("x")
        git("add", "file", cwd=work)
        git("commit", "-m", "Package release 1.0.0", cwd=work)
        git("tag", "1.0.0", cwd=work)
        git("remote", "add", "origin", f"file://{remote}", cwd=work)
        assert git("push", "origin", "master", "1.0.0", cwd=work).returncode == 0
        assert git("cat-file", "-t", "1.0.0", cwd=work).stdout.strip() == "commit", "tag is not lightweight"
        clone = git("clone", "--branch", "1.0.0", "--depth", "1", f"file://{remote}", str(root / "clone"))
        assert clone.returncode == 0 and "is not a commit" not in clone.stderr, f"clone warned: {clone.stderr}"
        print("ok lightweight tag clones without a warning")

try:
    check_lightweight_tag_clone()
except AssertionError as error:
    failed.append(str(error))
try:
    check_android_build_arguments()
except AssertionError as error:
    failed.append(str(error))
def check_release_manifest():
    check = source / "scripts/release_manifest.py"
    generated = subprocess.run(["python3", "-B", str(check), "render", "9.9.9", "0" * 64], capture_output=True, text=True, check=True).stdout
    real = subprocess.run(["python3", "-B", str(check), "check"], capture_output=True, text=True)
    assert real.returncode == 0, f"release manifest check failed on the repository: {real.stdout}{real.stderr}"
    with tempfile.TemporaryDirectory() as directory:
        for label, text, expect_ok in (
            ("generated release manifest", generated, True),
            ("manifest without the MediaLayerUI dependency of MediaLayerTesting", generated.replace('dependencies: ["MediaLayer", "MediaLayerUI"],\n      path: "MediaLayer/Sources/MediaLayerTesting"', 'dependencies: ["MediaLayer"],\n      path: "MediaLayer/Sources/MediaLayerTesting"'), False),
        ):
            manifest = Path(directory) / "Package.swift"
            manifest.write_text(text)
            result = subprocess.run(["python3", "-B", str(check), "check", str(manifest)], capture_output=True, text=True)
            assert (result.returncode == 0) == expect_ok, f"release manifest check wrong for {label}: {result.stdout}{result.stderr}"
    print("ok release manifest takes its dependencies from the dev manifest and the check rejects a missing one")

try:
    check_release_manifest()
except AssertionError as error:
    failed.append(str(error))
for publish in (False, True):
    try:
        run_case(publish)
    except (AssertionError, StopIteration) as error:
        failed.append(str(error))
if failed:
    raise SystemExit("\n".join(failed))
PY
