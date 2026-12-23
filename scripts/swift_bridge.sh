#!/usr/bin/env bash
# Packages the generated Swift binding and the Rust archives as static MediaLayerBridge frameworks.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
module=MediaLayerBridge

fail() { printf 'swift_bridge: %s\n' "$*" >&2; exit 1; }

[ "$#" -ge 3 ] || { echo "usage: swift_bridge.sh <build-dir> <xcframework> <cargo-target>=<staticlib>..." >&2; exit 2; }
build="$1"
output="$2"
shift 2
binding="$build/swift/medialayer.swift"
header="$build/swift/medialayerFFI.h"
modulemap="$build/swift/medialayerFFI.modulemap"
[ -s "$binding" ] || fail "missing $binding"
[ -s "$header" ] || fail "missing $header"
[ -s "$modulemap" ] || fail "missing $modulemap"

version="$(awk -F'"' '/^\[/ { package = ($0 == "[package]") } package && /^version[ \t]*=/ { print $2; exit }' "$root/core/Cargo.toml")"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "no package version in core/Cargo.toml"

# The C module only exists while the bridge compiles. No framework carries it.
include="$build/bridge/include"
mkdir -p "$include"
cp "$header" "$include/medialayerFFI.h"
cp "$modulemap" "$include/module.modulemap"

# The build copy gets @frozen public enums, an internal FFI import, internal RustBuffer helpers and the
# error conformance. Any unexpected shape stops the run.
source_copy="$build/bridge/medialayer.swift"
mkdir -p "$build/module-cache"
python3 -I - "$binding" "$source_copy" <<'PY'
import re
import sys

binding, output = sys.argv[1:]
conformance = "extension RecordingRefusal: Error {}"
text = open(binding, encoding="utf-8").read()


def require(condition, message):
    if not condition:
        sys.exit(f"swift_bridge: {message}")


require("@frozen" not in text, "generated binding already has @frozen")
require(conformance not in text.splitlines(), "generated binding already has the error conformance")
require(re.search(r"^public[ \t\n]+enum RecordingRefusal\b", text, re.M), "generated binding has no RecordingRefusal")

declared = re.findall(r'^([^/"\n]*)\benum [A-Z]\w*', text, re.M)
expected = sum(1 for head in declared if not head.lstrip().startswith(("fileprivate ", "private ")))
# uniffi may split "public" and "enum" across two lines.
frozen, count = re.subn(r"^public(?=[ \t]*\n?[ \t]*(?:indirect )?enum [A-Z])", "@frozen public", text, flags=re.M)
require(count > 0 and count == expected, f"froze {count} enums, expected {expected}")
require(re.search(r"^@frozen public enum MediaState\b", frozen, re.M), "MediaState is not frozen")
require(frozen.replace("@frozen ", "") == text, "binding changed beyond @frozen")

ffi_import = "#if canImport(medialayerFFI)\nimport medialayerFFI\n#endif\n"
blocks = frozen.count(ffi_import)
require(blocks == 1, f"found {blocks} FFI import blocks, expected 1")
imported = frozen.replace(ffi_import, "internal import medialayerFFI\n")

# UniFFI exports its RustBuffer lift and lower helpers for other crates. The bridge has no such crate.
helper = re.compile(
    r"^(#if swift\(>=5\.8\)\n@_documentation\(visibility: private\)\n#endif\n)public"
    r"(?= func FfiConverter\w+_(?:lift\(_ buf: RustBuffer\) throws -> \w+|lower\(_ value: \w+\) -> RustBuffer) \{$)",
    re.M,
)
internal, helpers = helper.subn(r"\1internal", imported)
require(helpers > 0, "generated binding has no RustBuffer helpers")
exposed = re.search(r"^(?:@\w+ )*(?:public|open)\b.*\b(?:RustBuffer|RustCallStatus|ForeignBytes)\b.*$", internal, re.M)
require(not exposed, f"public declaration exposes a C type: {exposed and exposed.group()}")

with open(output, "w", encoding="utf-8") as result:
    result.write(f"{internal}\n{conformance}\n")
PY

write_info_plist() {
  local plist="$1" supported="$2" minimum_key="$3" minimum="$4"
  cat > "$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>$module</string>
  <key>CFBundleIdentifier</key><string>com.noma4i.$module</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$module</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$supported</string></array>
  <key>$minimum_key</key><string>$minimum</string>
</dict>
</plist>
PLIST
}

frameworks=()
for pair in "$@"; do
  cargo_target="${pair%%=*}"
  library="${pair#*=}"
  case "$cargo_target" in
    aarch64-apple-darwin)
      sdk=macosx target=arm64-apple-macosx14.0 interface=arm64-apple-macos
      supported=MacOSX minimum_key=LSMinimumSystemVersion minimum=14.0 ;;
    aarch64-apple-ios-sim)
      sdk=iphonesimulator target=arm64-apple-ios17.0-simulator interface=arm64-apple-ios-simulator
      supported=iPhoneSimulator minimum_key=MinimumOSVersion minimum=17.0 ;;
    aarch64-apple-ios)
      sdk=iphoneos target=arm64-apple-ios17.0 interface=arm64-apple-ios
      supported=iPhoneOS minimum_key=MinimumOSVersion minimum=17.0 ;;
    aarch64-apple-tvos-sim)
      sdk=appletvsimulator target=arm64-apple-tvos17.0-simulator interface=arm64-apple-tvos-simulator
      supported=AppleTVSimulator minimum_key=MinimumOSVersion minimum=17.0 ;;
    aarch64-apple-tvos)
      sdk=appletvos target=arm64-apple-tvos17.0 interface=arm64-apple-tvos
      supported=AppleTVOS minimum_key=MinimumOSVersion minimum=17.0 ;;
    *) fail "unsupported cargo target $cargo_target" ;;
  esac
  [ -s "$library" ] || fail "missing $library"

  parent="$build/slices/$cargo_target"
  work="$build/bridge/$cargo_target"
  framework="$parent/$module.framework"
  content="$framework"
  mkdir -p "$parent" "$work"
  if [ "$sdk" = macosx ]; then
    content="$framework/Versions/A"
    mkdir -p "$content/Resources"
    ln -s A "$framework/Versions/Current"
    for entry in "$module" Modules Resources; do
      ln -s "Versions/Current/$entry" "$framework/$entry"
    done
  fi
  mkdir -p "$content/Modules/$module.swiftmodule"
  if [ "$sdk" = macosx ]; then
    write_info_plist "$content/Resources/Info.plist" "$supported" "$minimum_key" "$minimum"
  else
    write_info_plist "$content/Info.plist" "$supported" "$minimum_key" "$minimum"
  fi

  sdk_path="$(xcrun --sdk "$sdk" --show-sdk-path)"
  xcrun --sdk "$sdk" swiftc \
    -swift-version 5 -O -whole-module-optimization -parse-as-library \
    -module-name "$module" -target "$target" -sdk "$sdk_path" \
    -enable-library-evolution -I "$include" \
    -module-cache-path "$build/module-cache" \
    -emit-module -emit-module-path "$work/$module.swiftmodule" \
    -emit-module-interface-path "$content/Modules/$module.swiftmodule/$interface.swiftinterface" \
    -emit-object -o "$work/$module.o" \
    "$source_copy"
  ! grep -qE '^[^/]*\bimport[[:space:]]+medialayerFFI\b' "$content/Modules/$module.swiftmodule/"*.swiftinterface ||
    fail "a $cargo_target Swift interface imports medialayerFFI"
  xcrun --sdk "$sdk" libtool -static -o "$content/$module" "$work/$module.o" "$library"
  frameworks+=(-framework "$framework")
done

xcodebuild -create-xcframework "${frameworks[@]}" -output "$output"
