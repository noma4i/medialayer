#!/usr/bin/env python3
"""Diagnostic for Apple-only builds: compare local Swift symbol graphs with a brick lane report.

Publishes nothing and records no release evidence.
"""
import sys
from pathlib import Path

sys.dont_write_bytecode = True
from check_api_twins import compare, kotlin_symbols, swift_symbols
from release_evidence import read, require_kotlin_schema, require_swift_modules, root, swift_schema


def main(args):
    if len(args) != 2:
        sys.exit("usage: check_swift_parity.py <swift-graph-dir> <brick-lane.json>")
    swift = swift_schema(Path(args[0]))
    require_swift_modules(swift)
    kotlin = read(args[1])["schema"]
    require_kotlin_schema(kotlin)
    failures = compare(swift, kotlin, root / "scripts/api-twins.txt")
    print(f"Swift graphs: {len(swift)}, symbols: {len(swift_symbols(swift))}")
    print(f"Kotlin dumps: {len(kotlin)}, symbols: {len(kotlin_symbols(kotlin))}")
    print(f"symbols without twins: {len(failures)}")
    print("API comparison uses symbol, owner and arity; JVM erasure omits generic and nullable types.")
    if failures:
        sys.exit("API symbols without twins:\n" + "\n".join(failures))


try:
    main(sys.argv[1:])
except (KeyError, TypeError, OSError, ValueError) as error:
    sys.exit(f"swift parity: {error}")
