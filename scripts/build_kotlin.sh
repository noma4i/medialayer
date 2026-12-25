#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
source "$root/scripts/build_common.sh"
module="$root/kotlin"
part="${1:-all}"
case "$part" in --host | --abis | --release | all) ;; *) echo "usage: build_kotlin.sh [--host | --abis | --release]" >&2; exit 2 ;; esac

if [ "$part" != --host ]; then
  abi_names=(arm64-v8a armeabi-v7a x86_64 x86)
  if [ "$part" = --release ]; then
    abi_names=(arm64-v8a armeabi-v7a)
    rm -rf "$module/src/main/jniLibs/x86" "$module/src/main/jniLibs/x86_64"
  fi
  abis=()
  for abi in "${abi_names[@]}"; do abis+=(-t "$abi"); done
  (cd -- "$root/core" && cargo ndk "${abis[@]}" \
    -o "$module/src/main/jniLibs" build --release)
  "$root/scripts/build_heic.sh" "${abi_names[@]}"
  "$root/scripts/build_heic_pixels.sh" "${abi_names[@]}"
  find "$module/src/main/jniLibs" -name 'libmedialayer.so' | sort
fi

if [ "$part" != --abis ]; then
  bindgen="$(cargo build --manifest-path "$root/bindgen/Cargo.toml" --bin uniffi-bindgen --message-format=json-render-diagnostics | reported_artifact bin uniffi-bindgen)"
  library="$module/src/main/jniLibs/arm64-v8a/libmedialayer.so"
  if [ "$part" != --release ]; then
    library="$(cargo build --manifest-path "$root/core/Cargo.toml" --lib --message-format=json-render-diagnostics | reported_artifact cdylib medialayer)"
    dirname -- "$library" > "$module/host-library.path"
  fi
  (cd -- "$root/core" && "$bindgen" generate \
    --library "$library" --language kotlin --no-format \
    --out-dir "$module/src/main/kotlin")
  # UniffiLib initialises once before any native call, so the result layouts go right after its registration.
  generated="$module/src/main/kotlin/com/noma4i/medialayer/medialayer.kt"
  register='        Native.register(UniffiLib::class.java, findLibraryName(componentName = "medialayer"))'
  layout='        ForeignResults.layOut()'
  [ "$(grep -cxF -- "$register" "$generated")" = 1 ] || { echo "build_kotlin.sh: expected exactly 1 UniffiLib Native.register line in medialayer.kt, the UniFFI template changed" >&2; exit 1; }
  awk -v register="$register" -v layout="$layout" '{ print } $0 == register { print layout }' "$generated" > "$generated.laid_out"
  mv "$generated.laid_out" "$generated"
  [ "$(grep -cxF -- "$layout" "$generated")" = 1 ] || { echo "build_kotlin.sh: expected exactly 1 inserted ForeignResults.layOut() line in medialayer.kt, the UniFFI template changed" >&2; exit 1; }
fi
