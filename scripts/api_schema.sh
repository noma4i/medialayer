#!/usr/bin/env bash
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
case "${1:-}" in
  swift)
    git -C "$root" ls-files -z 'MediaLayer/Sources/**/*.swift' | python3 -c 'import pathlib,sys; paths=sys.stdin.buffer.read().split(b"\0"); root=pathlib.Path(sys.argv[1]); missing=[p.decode() for p in paths if p and not (root / p.decode()).is_file()]; sys.exit("missing tracked Swift sources: " + ", ".join(missing) if missing else 0)' "$root"
    built="$(python3 -B "$root/scripts/swift_products.py")"
    products="$(sed -n 1p <<< "$built")"
    target="$(sed -n 2p <<< "$built")"
    mkdir -p "$root/target/api-schema"
    output="$(mktemp -d "$root/target/api-schema/swift.XXXXXX")"
    sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
    for module in MediaLayerBridge MediaLayer MediaLayerUI MediaLayerTesting MediaLayerCapture; do
      xcrun swift-symbolgraph-extract -module-name "$module" -target "$target" -sdk "$sdk" -I "$products" -F "$products" -minimum-access-level public -output-dir "$output"
    done
    # A client of MediaLayer alone gets the public API and none of the C bindings.
    scratch="$(mktemp -d "$root/target/api-schema/client.XXXXXX")"
    trap 'rm -rf "$scratch"' EXIT
    cat > "$scratch/client.swift" <<'CLIENT'
import MediaLayer

_ = version()
_ = defaultLimits()

#if CHECK_FFI
_ = RustBuffer.self
#endif
CLIENT
    typecheck() { xcrun swiftc -typecheck -target "$target" -sdk "$sdk" -I "$products" -F "$products" "$@" "$scratch/client.swift"; }
    typecheck || { echo 'api_schema: a MediaLayer client does not typecheck' >&2; exit 1; }
    if typecheck -DCHECK_FFI >/dev/null 2>&1; then
      echo 'api_schema: RustBuffer is visible to a MediaLayer client' >&2
      exit 1
    fi
    printf '%s\n' "$output" > "$root/target/api-schema/swift-path"
    ;;
  kotlin)
    git -C "$root" ls-files -z 'kotlin/src/main/**/*.kt' 'kotlin/ui/src/main/**/*.kt' 'kotlin/testing/src/main/**/*.kt' | python3 -c 'import pathlib,sys; paths=sys.stdin.buffer.read().split(b"\0"); root=pathlib.Path(sys.argv[1]); missing=[p.decode() for p in paths if p and not (root / p.decode()).is_file()]; sys.exit("missing tracked Kotlin sources: " + ", ".join(missing) if missing else 0)' "$root"
    "${GRADLE:-gradle}" -p "$root/kotlin" --no-watch-fs :dumpPublicApi :ui:dumpPublicApi :testing:dumpPublicApi
    ;;
  *) echo 'usage: api_schema.sh <swift|kotlin>' >&2; exit 2 ;;
esac
