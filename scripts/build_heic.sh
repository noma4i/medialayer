#!/usr/bin/env bash
set -euo pipefail

usage() { echo "usage: build_heic.sh ABI... (arm64-v8a armeabi-v7a x86_64 x86)" >&2; exit 2; }
fail() { echo "build_heic.sh: $1" >&2; exit 1; }

[ "$#" -gt 0 ] || usage
for abi in "$@"; do
  case "$abi" in arm64-v8a | armeabi-v7a | x86_64 | x86) ;; *) usage ;; esac
done

script="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/$(basename -- "${BASH_SOURCE[0]}")"
root="$(dirname -- "$(dirname -- "$script")")"
ndk="${ANDROID_NDK_HOME:?build_heic.sh: ANDROID_NDK_HOME is not set}"
for bin in "$ndk"/toolchains/llvm/prebuilt/*/bin; do break; done
[ -x "$bin/llvm-readelf" ] || fail "no LLVM toolchain under $ndk"

version=8.0.4
digest=4ac09a40b68b0d5328c195b264ed92021d821bfc26dfba80c3be25c47aec2e3a
heic="$root/target/heic"
libraries=(avcodec avformat avutil)
jobs="${HEIC_JOBS:-$(getconf _NPROCESSORS_ONLN)}"
[ -n "${HEIC_JOBS:-}" ] || [ "$jobs" -le 10 ] || jobs=10

# 1 FFmpeg cache for every checkout. The lock covers each read and write, so it is held until exit.
cache="${XDG_CACHE_HOME:-$HOME/.cache}/medialayer/heic"
mkdir -p "$heic" "$cache"
cache="$(cd -- "$cache" && pwd -P)"
exec 9> "$cache/lock"
flock 9

archive="$cache/ffmpeg-$version.tar.xz"
# Release packaging reads this path, and the release archive ships the source here for offline rebuilds.
supplied="$heic/ffmpeg-$version.tar.xz"
work="$cache/work"
building=
trap 'rm -rf "$work" ${building:+"$building"}' EXIT
# A killed run leaves its work directory behind.
rm -rf "$work"
mkdir "$work"

verified() { [ -f "$1" ] && [ "$(sha256sum < "$1")" = "$digest  -" ]; }

fetch_source() {
  if ! verified "$archive"; then
    if verified "$supplied"; then
      cp "$supplied" "$work/source.part"
    else
      curl -fsSL --retry 2 --connect-timeout 20 --max-time 300 -o "$work/source.part" "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
    fi
    verified "$work/source.part" || fail "SHA256 mismatch for ffmpeg-$version.tar.xz"
    mv "$work/source.part" "$archive"
  fi
  ln -sfn "$archive" "$supplied"
}

extracted=
extract_source() {
  [ -z "$extracted" ] || return 0
  tar -xJf "$archive" -C "$work"
  extracted=1
}

check_configuration() {
  local components
  components="$(sed -nE 's/^#define CONFIG_([A-Z0-9_]+_(DECODER|ENCODER|HWACCEL|PARSER|DEMUXER|MUXER|PROTOCOL|BSF|FILTER|INDEV|OUTDEV)) 1$/\1/p' config_components.h | LC_ALL=C sort | tr '\n' ' ')"
  [ "$components" = "HEVC_DECODER HEVC_PARSER MOV_DEMUXER " ] || fail "unexpected components: $components"
  grep -qxF '#define FFMPEG_LICENSE "LGPL version 2.1 or later"' config.h || fail "license is not LGPL 2.1 or later"
}

check_library() {
  local file="$1" name="$2" alignment dynamic
  alignment="$("$bin/llvm-readelf" -lW "$file" | awk '$1 == "LOAD" { print $NF }' | LC_ALL=C sort -u)"
  [ "$alignment" = 0x4000 ] || fail "$file LOAD alignment is not 16 KiB: $alignment"
  dynamic="$("$bin/llvm-readelf" -dW "$file")"
  [[ "$dynamic" == *"Library soname: [$name]"* ]] || fail "$file SONAME is not $name"
}

build_abi() {
  local abi="$1" out="$2" triple name
  local arch=()
  case "$abi" in
    arm64-v8a) triple=aarch64-linux-android30 arch=(--arch=aarch64) ;;
    armeabi-v7a) triple=armv7a-linux-androideabi30 arch=(--arch=arm --cpu=armv7-a) ;;
    x86_64) triple=x86_64-linux-android30 arch=(--arch=x86_64) ;;
    x86) triple=i686-linux-android30 arch=(--arch=x86 --cpu=i686) ;;
  esac
  # x86asm never depends on a host nasm. i686 inline asm takes absolute addresses that a shared library cannot link.
  case "$abi" in
    x86_64) arch+=(--disable-x86asm) ;;
    x86) arch+=(--disable-x86asm --disable-inline-asm) ;;
  esac

  extract_source
  building="$out"
  rm -rf "$out"
  mkdir -p "$work/build" "$out/lib"
  (
    cd -- "$work/build"
    "../ffmpeg-$version/configure" --prefix="$out" --target-os=android "${arch[@]}" --enable-cross-compile \
      --cc="$bin/$triple-clang" --cxx="$bin/$triple-clang++" --ar="$bin/llvm-ar" --nm="$bin/llvm-nm" \
      --strip="$bin/llvm-strip" --ranlib="$bin/llvm-ranlib" \
      --enable-shared --disable-static --disable-gpl --disable-version3 --disable-nonfree \
      --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-network --disable-debug \
      --enable-avformat --enable-demuxer=mov --disable-avfilter --disable-swresample --disable-swscale \
      --disable-avdevice --enable-small --enable-decoder=hevc --enable-parser=hevc \
      --extra-cflags="-Oz -ffunction-sections -fdata-sections" \
      --extra-ldflags="-Wl,--gc-sections,--icf=safe,-z,max-page-size=16384"
    check_configuration
    make -j"$jobs"
    make install-headers
    for name in "${libraries[@]}"; do
      "$bin/llvm-strip" --strip-unneeded -o "$out/lib/lib$name.so" "lib$name/lib$name.so"
      check_library "$out/lib/lib$name.so" "lib$name.so"
    done
  )
  rm -rf "$work/build"
}

cached() {
  local out="$1" key="$2" name
  [ -f "$out/key" ] && [ "$(cat "$out/key")" = "$key" ] && [ -d "$out/include" ] || return 1
  for name in "${libraries[@]}"; do
    [ -s "$out/lib/lib$name.so" ] || return 1
  done
}

# 1 source version stays in the cache.
for stale in "$cache"/ffmpeg-*.tar.xz; do
  [ "$stale" = "$archive" ] || rm -f "$stale"
done
# Earlier recipe versions left sources and ABI builds in the checkout.
rm -rf "$heic/ffmpeg-$version" "$supplied.part"

# Packaging ships the sources, so the verified archive is present on cache hits too.
fetch_source

for abi in "$@"; do
  out="$cache/$abi"
  key="$({ cat "$script" "$ndk/source.properties"; printf '%s\n' "$digest" "$abi" "$ndk"; } | sha256sum)"
  if ! cached "$out" "$key"; then
    build_abi "$abi" "$out"
    printf '%s\n' "$key" > "$out/key"
    building=
  fi
  mkdir -p "$heic/$abi"
  rm -rf "$heic/$abi/include" "$heic/$abi/lib" "$heic/$abi/build" "$heic/$abi/key"
  ln -s "$out/include" "$heic/$abi/include"
  mkdir -p "$root/kotlin/src/main/jniLibs/$abi"
  for name in "${libraries[@]}"; do
    cp "$out/lib/lib$name.so" "$root/kotlin/src/main/jniLibs/$abi/"
  done
done
