#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
fail() { printf 'release_android: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 2 ] || fail 'usage: release_android.sh <version> <out-dir>'
version="$1"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][A-Za-z0-9.-]+)?$ ]] || fail 'version must be x.y.z with an optional qualifier'
source_tree="$(python3 "$root/scripts/release_evidence.py" tree)" || fail 'source tree is not clean'
out_dir="$(mkdir -p -- "$2" && cd -- "$2" && pwd -P)"
if [ -n "$(find "$out_dir" -mindepth 1 -maxdepth 1 -print -quit)" ]; then
  fail "output directory is not empty: $out_dir"
fi

bash "$root/scripts/build_kotlin.sh"
gradle="${GRADLE:-gradle}"
command -v "$gradle" >/dev/null || fail 'Gradle 9 not found: set GRADLE'
staging="$out_dir/maven"
mkdir -p "$staging"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
ffmpeg_source=target/heic/ffmpeg-8.0.4.tar.xz
ffmpeg_digest="$(sed -n 's/^digest=\([0-9a-f]\{64\}\)$/\1/p' "$root/scripts/build_heic.sh")"
[ -n "$ffmpeg_digest" ] || fail 'FFmpeg source digest is missing in scripts/build_heic.sh'
[ -s "$root/$ffmpeg_source" ] || fail "FFmpeg source is missing: $ffmpeg_source"
printf '%s  %s\n' "$ffmpeg_digest" "$root/$ffmpeg_source" | sha256sum -c --status || fail "FFmpeg source digest does not match: $ffmpeg_source"
ffmpeg_notice="$root/kotlin/src/main/assets/medialayer/ffmpeg/NOTICE.txt"
licences="$tmp/licences/medialayer/ffmpeg"
mkdir -p "$licences" "$tmp/source"
tar -xJf "$root/$ffmpeg_source" -C "$tmp/source" ffmpeg-8.0.4/COPYING.LGPLv2.1 ffmpeg-8.0.4/COPYING.GPLv2
cp "$tmp/source/ffmpeg-8.0.4/COPYING.LGPLv2.1" "$tmp/source/ffmpeg-8.0.4/COPYING.GPLv2" "$licences/"
cp "$root/scripts/build_heic.sh" "$licences/build_heic.sh"

"$gradle" -p "$root/kotlin" --no-watch-fs -PffmpegLicences="$tmp/licences" -PreleaseVersion="$version" -PstagingRepo="$staging" :publishReleasePublicationToStagingRepository :ui:publishReleasePublicationToStagingRepository :testing:publishReleasePublicationToStagingRepository

for artifact in medialayer medialayer-ui medialayer-testing; do
  artifact_dir="$staging/com/noma4i/$artifact/$version"
  for extension in aar pom module; do
    [ -s "$artifact_dir/$artifact-$version.$extension" ] || fail "missing $artifact $extension artifact"
  done
done

mkdir "$tmp/core-aar" "$tmp/core-classes" "$tmp/ui-aar" "$tmp/testing-aar"
(cd "$tmp/core-aar" && unzip -q "$staging/com/noma4i/medialayer/$version/medialayer-$version.aar")
for abi in arm64-v8a armeabi-v7a x86_64 x86; do
  [ -s "$tmp/core-aar/jni/$abi/libmedialayer.so" ] || fail "medialayer AAR missing ABI $abi"
  for library in libavformat libavcodec libavutil libmlheic; do
    [ -s "$tmp/core-aar/jni/$abi/$library.so" ] || fail "medialayer AAR missing $library.so for $abi"
  done
done
cmp -s "$ffmpeg_notice" "$tmp/core-aar/assets/medialayer/ffmpeg/NOTICE.txt" || fail 'medialayer AAR missing FFmpeg NOTICE.txt'
cmp -s "$root/scripts/build_heic.sh" "$tmp/core-aar/assets/medialayer/ffmpeg/build_heic.sh" || fail 'medialayer AAR missing FFmpeg build_heic.sh'
for text in COPYING.LGPLv2.1 COPYING.GPLv2; do
  cmp -s "$licences/$text" "$tmp/core-aar/assets/medialayer/ffmpeg/$text" || fail "medialayer AAR missing FFmpeg $text"
done
[ -s "$tmp/core-aar/classes.jar" ] || fail 'medialayer AAR missing classes.jar'
(cd "$tmp/core-classes" && unzip -q "$tmp/core-aar/classes.jar")
[ -n "$(find "$tmp/core-classes/com/noma4i/medialayer" -name '*.class' -print -quit 2>/dev/null)" ] || fail 'medialayer AAR missing Kotlin classes'
(cd "$tmp/ui-aar" && unzip -q "$staging/com/noma4i/medialayer-ui/$version/medialayer-ui-$version.aar")
[ -s "$tmp/ui-aar/classes.jar" ] || fail 'medialayer-ui AAR missing classes.jar'
for abi in arm64-v8a armeabi-v7a x86_64 x86; do
  [ -s "$tmp/ui-aar/jni/$abi/libgifclock.so" ] || fail "medialayer-ui AAR missing libgifclock.so for $abi"
done
for class in GifClockNative GifPixels; do
  grep -Fq "com.noma4i.medialayer.ui.$class " "$tmp/ui-aar/proguard.txt" || fail "medialayer-ui AAR missing consumer rule for $class"
done
grep -Fq '<artifactId>medialayer</artifactId>' "$staging/com/noma4i/medialayer-ui/$version/medialayer-ui-$version.pom" || fail 'medialayer-ui POM missing medialayer dependency'
(cd "$tmp/testing-aar" && unzip -q "$staging/com/noma4i/medialayer-testing/$version/medialayer-testing-$version.aar")
[ -s "$tmp/testing-aar/classes.jar" ] || fail 'medialayer-testing AAR missing classes.jar'
unzip -Z1 "$tmp/testing-aar/classes.jar" > "$tmp/testing-classes.list"
grep -Fxq 'com/noma4i/medialayer/testing/TestFetcher.class' "$tmp/testing-classes.list" || fail 'medialayer-testing AAR missing TestFetcher'
grep -Fq '<artifactId>medialayer</artifactId>' "$staging/com/noma4i/medialayer-testing/$version/medialayer-testing-$version.pom" || fail 'medialayer-testing POM missing medialayer dependency'

archive="$out_dir/medialayer-android.zip"
kotlin_entries=(src/main/kotlin/com/noma4i/medialayer/medialayer.kt)
for abi in arm64-v8a armeabi-v7a x86_64 x86; do
  for library in libmedialayer libavformat libavcodec libavutil libmlheic; do
    kotlin_entries+=("src/main/jniLibs/$abi/$library.so")
  done
done
(cd "$root/kotlin" && zip -q -r "$archive" "${kotlin_entries[@]}")
mkdir -p "$tmp/archive/ffmpeg/target/heic" "$tmp/archive/ffmpeg/scripts"
cp "$root/$ffmpeg_source" "$tmp/archive/ffmpeg/$ffmpeg_source"
cp "$root/scripts/build_heic.sh" "$tmp/archive/ffmpeg/scripts/build_heic.sh"
cp "$licences/COPYING.LGPLv2.1" "$licences/COPYING.GPLv2" "$ffmpeg_notice" "$tmp/archive/ffmpeg/"
(cd "$tmp/archive" && zip -q -r "$archive" ffmpeg)
archive_entries="$(unzip -Z1 "$archive")"
for entry in "${kotlin_entries[@]}" "ffmpeg/$ffmpeg_source" ffmpeg/scripts/build_heic.sh ffmpeg/COPYING.LGPLv2.1 ffmpeg/COPYING.GPLv2 ffmpeg/NOTICE.txt; do
  grep -Fxq "$entry" <<< "$archive_entries" || fail "Android archive missing $entry"
done
python3 "$root/scripts/release_evidence.py" android "$out_dir" "$source_tree"
printf 'Android release artifacts: %s\n' "$out_dir"
