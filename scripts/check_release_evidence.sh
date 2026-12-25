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
    for module in ("MediaLayer", "MediaLayerBridge", "MediaLayerUI", "MediaLayerTesting", "MediaLayerCapture"):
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
    swift_steps = {"ios-slices", "swift-test", "swift-test-tvos", "api-schema-swift", "doc-fences-swift", "gen-consumer-swift"}
    kotlin_steps = {"kotlin-bindings", "gradle-test", "api-schema-kotlin", "doc-fences-kotlin"}
    apple_steps = swift_steps | {"ios-device"}
    workspace_steps = apple_steps | {"cargo-test"}
    cases = {
        "scripts/check_swift_test.sh": ({"swift-test", "swift-test-tvos", "gen-consumer-swift"}, set()),
        "scripts/check_gen_consumers.sh": ({"gen-consumer-swift"}, {"gradle-test"}),
        "scripts/build_ios.sh": (apple_steps, set()),
        "scripts/swift_bridge.sh": (apple_steps, set()),
        "scripts/swift_cancellation.py": (apple_steps, set()),
        "scripts/swift_async.swift": (apple_steps, set()),
        "scripts/build_kotlin.sh": (set(), kotlin_steps),
        "scripts/build_heic.sh": (set(), kotlin_steps),
        "scripts/build_heic_pixels.sh": (set(), kotlin_steps),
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
    notice = "kotlin/src/main/assets/medialayer/ffmpeg/NOTICE.txt"
    (root / notice).parent.mkdir(parents=True)
    shutil.copy(source / notice, root / notice)
    tarball = b"ffmpeg source"
    (root / "scripts/build_heic.sh").write_text(f"digest={hashlib.sha256(tarball).hexdigest()}\n")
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
    libraries = [f"{abi}/{name}.so" for abi in abis for name in ("libmedialayer", "libavformat", "libavcodec", "libavutil", "libmlheic")]
    licences = {name: f"{name} text" for name in ("COPYING.LGPLv2.1", "COPYING.GPLv2")}
    zipped = {f"src/main/jniLibs/{library}": "so" for library in libraries}
    zipped["src/main/kotlin/com/noma4i/medialayer/medialayer.kt"] = "kotlin binding"
    zipped["ffmpeg/target/heic/ffmpeg-8.0.4.tar.xz"] = tarball
    recipe = (root / "scripts/build_heic.sh").read_bytes()
    zipped["ffmpeg/scripts/build_heic.sh"] = recipe
    zipped.update({f"ffmpeg/{name}": text for name, text in licences.items()})
    zipped["ffmpeg/NOTICE.txt"] = (root / notice).read_bytes()
    jar_data = io.BytesIO()
    with zipfile.ZipFile(jar_data, "w") as jar:
        jar.writestr("com/noma4i/medialayer/Media.class", "class")
    packaged = {f"jni/{library}": "so" for library in libraries}
    packaged["classes.jar"] = jar_data.getvalue()
    packaged.update({f"assets/medialayer/ffmpeg/{name}": text for name, text in licences.items()})
    packaged["assets/medialayer/ffmpeg/NOTICE.txt"] = (root / notice).read_bytes()
    packaged["assets/medialayer/ffmpeg/build_heic.sh"] = recipe
    def pack(path, entries):
        with zipfile.ZipFile(path, "w") as archive:
            for entry, data in entries.items():
                archive.writestr(entry, data)
    pack(android / "medialayer-android.zip", zipped)
    for name in ("medialayer", "medialayer-ui", "medialayer-testing"):
        directory = android / f"maven/com/noma4i/{name}/3.26.2"
        directory.mkdir(parents=True)
        pack(directory / f"{name}-3.26.2.aar", packaged if name == "medialayer" else {"classes.jar": jar_data.getvalue()})
        (directory / f"{name}-3.26.2.pom").write_text("<artifactId>medialayer</artifactId>")
        (directory / f"{name}-3.26.2.module").write_text("{}")
    evidence("android", android, old_tree)
    old_evidence = (android / "source-evidence.json").read_bytes()
    (root / "core/Cargo.toml").write_text('[package]\nversion = "3.26.2"\n')
    (root / "CHANGELOG.md").write_text("## 3.26.2 - 2026-01-02\n\nRelease.\n")
    git("add", ".")
    git("commit", "-m", "Release 3.26.2")
    current_tree = evidence("tree")
    def refused(path, entries, entry, data, message):
        broken = dict(entries)
        if data is None:
            del broken[entry]
        else:
            broken[entry] = data
        pack(path, broken)
        result = run("bash", root / "scripts/release.sh", "3.26.2", "--android", android, "--report", base / "checks.json", success=False)
        if message not in result.stderr:
            raise AssertionError(f"{entry}: expected '{message}', got: {result.stderr}")
        pack(path, entries)
    archive_path = android / "medialayer-android.zip"
    for entry in zipped:
        if entry.startswith("ffmpeg/") or "/libav" in entry or "/libmlheic" in entry:
            refused(archive_path, zipped, entry, None, f"Android archive missing {entry}")
    refused(archive_path, zipped, "ffmpeg/target/heic/ffmpeg-8.0.4.tar.xz", b"other source", "FFmpeg source digest does not match")
    refused(archive_path, zipped, "ffmpeg/NOTICE.txt", "other notice", "different FFmpeg NOTICE.txt")
    aar_path = android / "maven/com/noma4i/medialayer/3.26.2/medialayer-3.26.2.aar"
    for abi in abis:
        for name in ("libavformat", "libavcodec", "libavutil", "libmlheic"):
            refused(aar_path, packaged, f"jni/{abi}/{name}.so", None, f"medialayer AAR missing {name}.so for {abi}")
    refused(archive_path, zipped, "ffmpeg/scripts/build_heic.sh", b"other recipe", "Android archive has a different FFmpeg build_heic.sh")
    refused(aar_path, packaged, "assets/medialayer/ffmpeg/build_heic.sh", b"other recipe", "medialayer AAR missing FFmpeg build_heic.sh")
    for name in ("NOTICE.txt", "build_heic.sh", *licences):
        refused(aar_path, packaged, f"assets/medialayer/ffmpeg/{name}", None, f"medialayer AAR missing FFmpeg {name}")
    print("ok release rejects an Android result without FFmpeg libraries, source or notice")
    schema = root / "target/api-schema/swift"
    schema.mkdir(parents=True)
    for module in ("MediaLayer", "MediaLayerBridge", "MediaLayerUI", "MediaLayerTesting", "MediaLayerCapture"):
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

sys.dont_write_bytecode = True
sys.path.insert(0, str(source / "scripts"))
import json
from check_api_twins import swift_symbols

def symbol(precise, kind, path, declaration="", parameters=(), returns=None):
    fragments = lambda identifier: [{"kind": "typeIdentifier", "spelling": "T", "preciseIdentifier": identifier}]
    result = {"identifier": {"precise": precise}, "kind": {"identifier": "swift." + kind}, "pathComponents": path.split("."), "declarationFragments": [{"kind": "text", "spelling": declaration}]}
    if parameters:
        result["functionSignature"] = {"parameters": [{"declarationFragments": fragments(item)} for item in parameters], "returns": fragments(returns) if returns else []}
    return result

def witnesses(owner, name):
    return [
        symbol(owner + "eq", "func.op", name + ".==(_:_:)", parameters=[owner, owner], returns="s:Sb"),
        symbol(owner + "hash", "method", name + ".hash(into:)", "func hash(into hasher: inout Hasher)", ["s:s6HasherV"]),
        symbol(owner + "value", "property", name + ".hashValue", "var hashValue: Int { get }"),
    ]

def graph(module, symbols, conforming):
    relationships = [{"kind": "conformsTo", "source": owner, "target": target} for owner in conforming for target in ("s:SQ", "s:SH")]
    for item in symbols:
        precise = item["identifier"]["precise"]
        for suffix in ("eq", "hash", "value"):
            if precise.endswith(suffix):
                relationships.append({"kind": "memberOf", "source": precise, "target": precise[: -len(suffix)]})
    return json.dumps({"module": {"name": module}, "symbols": symbols, "relationships": relationships})

imported = [
    symbol("c:@F@ffi_call", "func", "ffi_call()"),
    symbol("c:@S@Buffer", "struct", "Buffer"),
    symbol("c:@S@Buffer@FI@len", "property", "Buffer.len"),
    symbol("c:bridge.h@T@Callback", "typealias", "Callback"),
    symbol("s:So6BufferVABycfc", "init", "Buffer.init()"),
]
kept = [
    symbol("s:real", "method", "Record.send()"),
    symbol("s:So6ObjectC4makeACycfc", "init", "Object.init()"),
    symbol("c:@M@MediaLayerBridge@objc(cs)Player", "class", "Player"),
    symbol("s:Plaineq", "func.op", "Plain.==(_:_:)", parameters=["s:Plain", "s:Plain"], returns="s:Sb"),
    symbol("s:Plainhash", "method", "Plain.hash(into:)", "func hash(into hasher: inout Hasher)", ["s:s6HasherV"]),
    symbol("s:Plainvalue", "property", "Plain.hashValue", "var hashValue: Int { get }"),
    symbol("s:Mixedeq", "func.op", "Mixed.==(_:_:)", parameters=["s:Mixed", "s:Si"], returns="s:Sb"),
    symbol("s:Mixedhash", "method", "Mixed.hash(into:)", "func hash(into value: Int)", ["s:Si"]),
    symbol("s:Mixedvalue", "property", "Mixed.hashValue", "var hashValue: Int { get set }"),
]
def precise_of(*graphs):
    return {entry.rsplit(" ", 1)[1] for _, entry in swift_symbols(graphs)}

def identifiers(symbols):
    return {item["identifier"]["precise"] for item in symbols}

bridge = graph("MediaLayerBridge", imported + witnesses("s:Record", "Record") + kept, ["s:Record", "s:Mixed"])
if precise_of(bridge) != identifiers(imported + kept):
    raise AssertionError(f"bridge filter kept {sorted(precise_of(bridge))}")
print("ok Swift parity keeps C imports and drops only protocol witnesses of the bridge module")
other = imported + witnesses("s:Record", "Record")
if precise_of(graph("MediaLayer", other, ["s:Record"])) != identifiers(other):
    raise AssertionError("bridge filter reached another module")
print("ok Swift parity keeps the same symbols of other modules")
PY
