#!/usr/bin/env bash
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
python3 - "$root" <<'PY'
import os
import hashlib
import io
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

source = Path(sys.argv[1])
with tempfile.TemporaryDirectory() as temporary:
    base = Path(temporary)
    root = base / "repo"
    (root / "scripts").mkdir(parents=True)
    for name in ("release_evidence.py", "check_medialayer.sh", "check_steps.sh"):
        shutil.copy(source / "scripts" / name, root / "scripts" / name)
    (root / "scripts/check_api_twins.py").write_text("def compare(*args): return []\n")
    (root / ".gitignore").write_text("target/\n**/build/\n")
    swift = root / "target/ios-build/swift/medialayer.swift"
    swift_source = root / "MediaLayer/Sources/MediaLayer/Media.swift"
    kotlin = root / "kotlin/src/main/kotlin/com/noma4i/medialayer/medialayer.kt"
    for path in (swift, swift_source, kotlin):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(path.suffix)
    core = root / "core/src/lib.rs"
    core.parent.mkdir(parents=True)
    core.write_text("core source")
    env = dict(os.environ, GIT_AUTHOR_NAME="test", GIT_AUTHOR_EMAIL="test@example.invalid", GIT_COMMITTER_NAME="test", GIT_COMMITTER_EMAIL="test@example.invalid")
    def git(*args):
        return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, text=True, env=env).stdout.strip()
    def evidence(*args, success=True):
        result = subprocess.run(["python3", str(root / "scripts/release_evidence.py"), *map(str, args)], capture_output=True, text=True)
        if (result.returncode == 0) != success:
            raise AssertionError(f"{args}: {result.stderr}")
        return result.stdout.strip()
    git("init")
    git("add", ".")
    git("commit", "-m", "Add sources")
    source_tree = evidence("tree")
    schema = root / "target/api-schema/swift"
    schema.mkdir(parents=True)
    for module in ("MediaLayer", "MediaLayerBridge", "MediaLayerUI", "MediaLayerTesting"):
        (schema / f"{module}.symbols.json").write_text('{"module":{"name":"' + module + '"}}')
    (schema.parent / "swift-path").write_text(str(schema))
    for directory in ("kotlin", "kotlin/ui", "kotlin/testing"):
        output = root / directory / "build/api/public.api"
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text("schema")
    android, stage = base / "android", base / "stage"
    android.mkdir()
    stage.mkdir()
    with zipfile.ZipFile(android / "medialayer-android.zip", "w") as archive:
        archive.write(kotlin, "src/main/kotlin/com/noma4i/medialayer/medialayer.kt")
    shutil.copy(android / "medialayer-android.zip", stage / "medialayer-android.zip")
    shutil.copy(swift, stage / "medialayer.swift")
    evidence("android", android, source_tree)
    evidence("stage", stage, source_tree)
    def lane(name, tree_id):
        evidence("lane", name, base / f"{name}.json", tree_id, *evidence("steps", name).split())
    lane("mac", source_tree)
    lane("brick", source_tree)
    args = (base / "mac.json", base / "brick.json", android, stage, base / "checks.json")
    evidence("merge", *args)
    evidence("verify", base / "checks.json", android, stage, "HEAD")
    (android / "medialayer-android.zip").write_bytes(b"other archive")
    evidence("verify", base / "checks.json", android, stage, "HEAD", success=False)
    shutil.copy(stage / "medialayer-android.zip", android / "medialayer-android.zip")
    bridge_schema = schema / "MediaLayerBridge.symbols.json"
    bridge_graph = bridge_schema.read_text()
    bridge_schema.unlink()
    evidence("lane", "mac", base / "omitted.json", source_tree, *evidence("steps", "mac").split(), success=False)
    bridge_schema.write_text(bridge_graph)
    print("ok mac evidence rejects a Swift schema without the bridge module")
    swift.write_text("drifted binding")
    evidence("verify", base / "checks.json", android, stage, "HEAD", success=False)
    shutil.copy(swift, stage / "medialayer.swift")
    evidence("stage", stage, source_tree)
    evidence("merge", *args, success=False)
    print("ok release evidence rejects a drifted Swift binding")
    swift.write_text("other binding")
    swift_source.write_text("other source")
    git("add", ".")
    git("commit", "-m", "Change source")
    evidence("merge", *args, success=False)
    evidence("verify", base / "checks.json", android, stage, "HEAD", success=False)
    changed_tree = evidence("tree")
    lane("mac", changed_tree)
    shutil.copy(swift, stage / "medialayer.swift")
    evidence("stage", stage, changed_tree)
    evidence("merge", *args)
    evidence("verify", base / "checks.json", android, stage, "HEAD")
    print("ok a Swift-only edit keeps the Kotlin lane report and the Android evidence valid")
    (root / "kotlin/Extra.kt").write_text("changed")
    git("add", ".")
    git("commit", "-m", "Change Kotlin")
    changed_tree = evidence("tree")
    lane("mac", changed_tree)
    evidence("merge", *args, success=False)
    print("ok release evidence rejects changed artifacts and source trees")
    def reusable():
        return evidence("reusable", "mac", base / "mac.json").split()
    if "ios-device" not in reusable():
        raise AssertionError("ios-device is not reused on unchanged inputs")
    core.write_text("changed core")
    listed = subprocess.run(["bash", str(root / "scripts/check_medialayer.sh"), "--fast", "--list"], check=True, capture_output=True, text=True, env=env).stdout
    if "|cargo-test|" not in listed or "ship|" in listed:
        raise AssertionError(f"--fast selected the wrong steps: {listed}")
    git("add", ".")
    git("commit", "-m", "Change core")
    if "ios-device" in reusable():
        raise AssertionError("ios-device is reused after a core change")
    for selector in ("-", "absent/ missing.txt"):
        evidence("inputhash", selector, success=False)
    print("ok ios-device evidence follows its inputs and empty selectors fail closed")

    cheap = {"zoo", "docs", "invariants", "build-modes", "release-evidence"}
    swift_steps = {"ios-slices", "swift-test", "api-schema-swift", "doc-fences-swift", "gen-consumer-swift"}
    kotlin_steps = {"kotlin-bindings", "gradle-test", "api-schema-kotlin", "doc-fences-kotlin"}
    apple_steps = swift_steps | {"ios-device"}
    workspace_steps = apple_steps | {"cargo-test"}
    cases = {
        "scripts/check_swift_test.sh": ({"swift-test", "gen-consumer-swift"}, set()),
        "scripts/check_gen_consumers.sh": ({"gen-consumer-swift"}, {"gradle-test"}),
        "scripts/build_ios.sh": (apple_steps, set()),
        "scripts/swift_bridge.sh": (apple_steps, set()),
        "scripts/swift_cancellation.py": (apple_steps, set()),
        "scripts/swift_async.swift": (apple_steps, set()),
        "scripts/build_kotlin.sh": (set(), kotlin_steps),
        "scripts/release_android.sh": (set(), {"kotlin-bindings"}),
        "scripts/build_common.sh": (workspace_steps, kotlin_steps),
        "scripts/check_medialayer.sh": (workspace_steps, kotlin_steps),
        "scripts/check_steps.sh": (workspace_steps, kotlin_steps),
        "scripts/check_bounded.sh": (workspace_steps, kotlin_steps),
        "Cargo.toml": (workspace_steps, kotlin_steps),
        "core/src/lib.rs": (workspace_steps, kotlin_steps),
        "bindgen/src/main.rs": (workspace_steps, kotlin_steps),
        "third_party/proc-macro-error2/src/lib.rs": (workspace_steps, kotlin_steps),
        "gen/src/lib.rs": (swift_steps | {"cargo-test"}, kotlin_steps),
        "scripts/api_schema.sh": ({"api-schema-swift"}, {"api-schema-kotlin"}),
        "scripts/swift_products.py": ({"api-schema-swift", "doc-fences-swift"}, set()),
        "MediaLayer/Tests/Example.swift": (swift_steps, set()),
        "kotlin/ui/src/test/Example.kt": (set(), kotlin_steps),
    }
    for name in cases:
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.exists():
            path.write_text("# base\n")
    git("add", ".")
    git("commit", "-m", "Add step inputs")
    base_tree = evidence("tree")
    lane("mac", base_tree)
    lane("brick", base_tree)
    for name, expected in cases.items():
        path = root / name
        original = path.read_text()
        path.write_text(original + "# changed\n")
        git("add", ".")
        git("commit", "-m", "Change step input")
        for lane_name, invalid in zip(("mac", "brick"), expected):
            kept = set(evidence("reusable", lane_name, base / f"{lane_name}.json").split())
            actual = set(evidence("steps", lane_name).split()) - kept - cheap
            if actual != invalid:
                raise AssertionError(f"{name}: {lane_name} invalidated {sorted(actual)}, expected {sorted(invalid)}")
        path.write_text(original)
        git("add", ".")
        git("commit", "-m", "Restore step input")
    print("ok each check step reruns only when its own inputs change")

with tempfile.TemporaryDirectory() as temporary:
    base = Path(temporary)
    root, android = base / "repo", base / "android"
    (root / "scripts").mkdir(parents=True)
    (root / "core").mkdir()
    (root / "target/ios-build/swift").mkdir(parents=True)
    (root / "kotlin/src/main/kotlin/com/noma4i/medialayer").mkdir(parents=True)
    for name in ("release.sh", "release_evidence.py", "check_medialayer.sh", "check_steps.sh"):
        shutil.copy(source / "scripts" / name, root / "scripts" / name)
    (root / "scripts/check_api_twins.py").write_text("def compare(*args): return []\n")
    (root / ".gitignore").write_text("target/\n**/build/\n")
    (root / "core/Cargo.toml").write_text('[package]\nversion = "3.26.1"\n')
    (root / "CHANGELOG.md").write_text("## 3.26.1 - 2026-01-01\n")
    (root / "target/ios-build/swift/medialayer.swift").write_text("swift binding")
    (root / "kotlin/src/main/kotlin/com/noma4i/medialayer/medialayer.kt").write_text("kotlin binding")
    env = dict(os.environ, GIT_AUTHOR_NAME="test", GIT_AUTHOR_EMAIL="test@example.invalid", GIT_COMMITTER_NAME="test", GIT_COMMITTER_EMAIL="test@example.invalid")
    def run(*args, success=True):
        result = subprocess.run(list(map(str, args)), cwd=root, env=env, capture_output=True, text=True)
        if (result.returncode == 0) != success:
            raise AssertionError(f"{args}: {result.stdout}\n{result.stderr}")
        return result
    def git(*args):
        return run("git", *args).stdout.strip()
    def evidence(*args):
        return run("python3", root / "scripts/release_evidence.py", *args).stdout.strip()
    git("init", "-b", "master")
    git("add", ".")
    git("commit", "-m", "Add sources")
    git("tag", "3.26.1")
    old_tree = evidence("tree")
    android.mkdir()
    abis = ("arm64-v8a", "armeabi-v7a", "x86_64", "x86")
    with zipfile.ZipFile(android / "medialayer-android.zip", "w") as archive:
        for abi in abis:
            archive.writestr(f"src/main/jniLibs/{abi}/libmedialayer.so", "so")
        archive.writestr("src/main/kotlin/com/noma4i/medialayer/medialayer.kt", "kotlin binding")
    jar_data = io.BytesIO()
    with zipfile.ZipFile(jar_data, "w") as jar:
        jar.writestr("com/noma4i/medialayer/Media.class", "class")
    for name in ("medialayer", "medialayer-ui", "medialayer-testing"):
        directory = android / f"maven/com/noma4i/{name}/3.26.2"
        directory.mkdir(parents=True)
        with zipfile.ZipFile(directory / f"{name}-3.26.2.aar", "w") as aar:
            aar.writestr("classes.jar", jar_data.getvalue())
            if name == "medialayer":
                for abi in abis:
                    aar.writestr(f"jni/{abi}/libmedialayer.so", "so")
        (directory / f"{name}-3.26.2.pom").write_text("<artifactId>medialayer</artifactId>")
        (directory / f"{name}-3.26.2.module").write_text("{}")
    evidence("android", android, old_tree)
    old_evidence = (android / "source-evidence.json").read_bytes()
    (root / "core/Cargo.toml").write_text('[package]\nversion = "3.26.2"\n')
    (root / "CHANGELOG.md").write_text("## 3.26.2 - 2026-01-02\n\nRelease.\n")
    git("add", ".")
    git("commit", "-m", "Release 3.26.2")
    current_tree = evidence("tree")
    schema = root / "target/api-schema/swift"
    schema.mkdir(parents=True)
    for module in ("MediaLayer", "MediaLayerBridge", "MediaLayerUI", "MediaLayerTesting"):
        (schema / f"{module}.symbols.json").write_text('{"module":{"name":"' + module + '"}}')
    (schema.parent / "swift-path").write_text(str(schema))
    for directory in ("kotlin", "kotlin/ui", "kotlin/testing"):
        output = root / directory / "build/api/public.api"
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text("schema")
    stage = root / "target/release-3.26.2"
    stage.mkdir(parents=True)
    shutil.copy(android / "medialayer-android.zip", stage / "medialayer-android.zip")
    (stage / "medialayer.swift").write_text("swift binding")
    (stage / "MediaLayerFFI.xcframework.zip").write_bytes(b"swift archive")
    (stage / "medialayer-gen-macos-universal").write_bytes(b"generator")
    names = ("MediaLayerFFI.xcframework.zip", "medialayer.swift", "medialayer-android.zip", "medialayer-gen-macos-universal")
    (stage / "SHA256SUMS").write_text("".join(f"{hashlib.sha256((stage / name).read_bytes()).hexdigest()}  {name}\n" for name in names))
    evidence("stage", stage, current_tree)
    for name in ("mac", "brick"):
        evidence("lane", name, base / f"{name}.json", current_tree, *evidence("steps", name).split())
    evidence("android", android, current_tree)
    evidence("merge", base / "mac.json", base / "brick.json", android, stage, base / "checks.json")
    (android / "source-evidence.json").write_bytes(old_evidence)
    result = run("bash", root / "scripts/release.sh", "3.26.2", "--android", android, "--report", base / "checks.json", success=False)
    if "Android artifacts do not match their source evidence" not in result.stderr:
        raise AssertionError(f"dry run did not reject the old Android tree: {result.stderr}")
    print("ok release dry run rejects an Android archive from another tree")
    evidence("android", android, current_tree)
    (root / "Package.swift").write_text("package manifest")
    git("add", "Package.swift")
    git("commit", "-m", "Package release 3.26.2")
    result = run("bash", root / "scripts/release.sh", "3.26.2", "--android", android, "--report", base / "checks.json", success=False)
    if "checks report does not match release" in result.stderr or "End-of-central-directory" not in result.stderr:
        raise AssertionError(f"package retry did not reach the archive check: {result.stderr}")
    print("ok package retry accepts the checked source tree")
PY
