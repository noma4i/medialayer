#!/usr/bin/env bash
set -euo pipefail

usage() { echo "usage: build_heic_pixels.sh ABI... (arm64-v8a armeabi-v7a x86_64 x86)" >&2; exit 2; }
fail() { echo "build_heic_pixels.sh: $1" >&2; exit 1; }

[ "$#" -gt 0 ] || usage
for abi in "$@"; do
  case "$abi" in arm64-v8a | armeabi-v7a | x86_64 | x86) ;; *) usage ;; esac
done

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
ndk="${ANDROID_NDK_HOME:?build_heic_pixels.sh: ANDROID_NDK_HOME is not set}"
for bin in "$ndk"/toolchains/llvm/prebuilt/*/bin; do break; done
[ -x "$bin/llvm-readelf" ] || fail "no LLVM toolchain under $ndk"

# heic_cubes.S names heic_colour.bin relative to the working directory.
jni="$root/kotlin/ui/src/main/jni"
sources=(heic_read.cpp heic_pixels.cpp heic_colour.cpp heic_cubes.S)
libraries=(avformat avcodec avutil)
# In LC_ALL=C order: check_library compares the whole export list.
jni_exports=(
  Java_com_noma4i_medialayer_ui_HeicNative_decode
  Java_com_noma4i_medialayer_ui_HeicNative_dimensions
  Java_com_noma4i_medialayer_ui_HeicNative_layout
)

work=
trap '[ -z "$work" ] || rm -rf "$work"' EXIT

check_library() {
  local file="$1" alignment dynamic needed name exports foreign
  alignment="$("$bin/llvm-readelf" -lW "$file" | awk '$1 == "LOAD" { print $NF }' | LC_ALL=C sort -u)"
  [ "$alignment" = 0x4000 ] || fail "$file LOAD alignment is not 16 KiB: $alignment"
  dynamic="$("$bin/llvm-readelf" -dW "$file")"
  [[ "$dynamic" == *"Library soname: [libmlheic.so]"* ]] || fail "$file SONAME is not libmlheic.so"
  needed="$(sed -nE 's/.*\(NEEDED\).*\[(.*)\]$/\1/p' <<< "$dynamic")"
  for name in "${libraries[@]}" jnigraphics; do
    grep -qxF "lib$name.so" <<< "$needed" || fail "$file does not need lib$name.so"
  done
  foreign="$(grep -vxE 'lib(avformat|avcodec|avutil|jnigraphics|c|m|dl)\.so' <<< "$needed" || true)"
  [ -z "$foreign" ] || fail "$file needs unexpected libraries: $foreign"
  exports="$("$bin/llvm-nm" -D --defined-only "$file" | awk '{ print $NF }' | LC_ALL=C sort)"
  [ "$exports" = "$(printf '%s\n' "${jni_exports[@]}")" ] ||
    fail "$file must export only ${jni_exports[*]}, exports: ${exports:-nothing}"
}

build_abi() {
  local abi="$1" triple name
  case "$abi" in
    arm64-v8a) triple=aarch64-linux-android30 ;;
    armeabi-v7a) triple=armv7a-linux-androideabi30 ;;
    x86_64) triple=x86_64-linux-android30 ;;
    x86) triple=i686-linux-android30 ;;
  esac
  local include="$root/target/heic/$abi/include" out="$root/kotlin/src/main/jniLibs/$abi"
  # A failed build must not leave the library of an older source.
  rm -f "$out/libmlheic.so"
  [ -d "$include" ] || fail "FFmpeg headers are missing: $include (run build_heic.sh $abi)"
  for name in "${libraries[@]}"; do
    [ -s "$out/lib$name.so" ] || fail "FFmpeg library is missing: $out/lib$name.so (run build_heic.sh $abi)"
  done

  work="$(mktemp -d "$root/target/heic/pixels.XXXXXX")"
  { printf '{ global:'; printf ' %s;' "${jni_exports[@]}"; printf ' local: *; };\n'; } > "$work/exports.map"
  (
    cd -- "$jni"
    "$bin/$triple-clang++" -shared -std=c++17 -Oz -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections \
      "-ffile-prefix-map=$root=." -I"$include" "${sources[@]}" -o "$work/linked.so" \
      -static-libstdc++ -L"$out" -Wl,--no-as-needed -lavformat -lavcodec -lavutil -ljnigraphics \
      -Wl,--gc-sections,--no-undefined,-z,max-page-size=16384,-soname,libmlheic.so \
      "-Wl,--exclude-libs,ALL,--version-script=$work/exports.map"
  )
  "$bin/llvm-strip" --strip-unneeded -o "$work/libmlheic.so" "$work/linked.so"
  check_library "$work/libmlheic.so"
  mv "$work/libmlheic.so" "$out/libmlheic.so"
  rm -rf "$work"
  work=
}

# The headers are links into the shared cache of build_heic.sh. Another checkout must not replace them now.
lock="${XDG_CACHE_HOME:-$HOME/.cache}/medialayer/heic/lock"
[ -f "$lock" ] || fail "FFmpeg cache is missing (run build_heic.sh $*)"
exec 9< "$lock"
flock -s 9

for abi in "$@"; do build_abi "$abi"; done
