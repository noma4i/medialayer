#!/usr/bin/env python3
# Diagnostic only: patches RatedAnimation.kt in a temporary copy, never in a git checkout.
# An endless 1x GIF whose delays are all at least <threshold-ms> is left to Coil.
# Usage: python3 scripts/gif-bench/threshold_probe.py <temp-root> <threshold-ms>
import re
import sys
from pathlib import Path

SOURCE = "kotlin/ui/src/main/kotlin/com/noma4i/medialayer/ui/RatedAnimation.kt"

ANCHOR = """internal fun gifPlayback(bytes: ByteArray, multiplier: Double, rate: Double, repeats: Repeats, check: () -> Unit): GifPlayback? {
  val gif = gifFrames(bytes) ?: return null
"""

PATCHED = "gif.delaysMs.all { it >= "


def main(arguments):
    if len(arguments) != 2:
        sys.exit("usage: threshold_probe.py <temp-root> <threshold-ms>")
    if not re.fullmatch(r"[1-9][0-9]{0,5}", arguments[1]):
        sys.exit(f"refused: threshold-ms must be a positive integer, got {arguments[1]!r}")
    root = Path(arguments[0]).resolve()
    if any((place / ".git").exists() for place in (root, *root.parents)):
        sys.exit(f"refused: {root} is inside a git checkout")
    target = (root / SOURCE).resolve()
    if not target.is_relative_to(root) or not target.is_file():
        sys.exit(f"refused: no {SOURCE} inside {root}")
    text = target.read_text()
    if PATCHED in text:
        sys.exit(f"refused: {target} is already patched")
    if text.count(ANCHOR) != 1:
        sys.exit(f"refused: expected 1 anchor, found {text.count(ANCHOR)}")
    line = f"  if (rate == 1.0 && repeats == Repeats.Forever && {PATCHED}{arguments[1]} }}) return null\n"
    target.write_text(text.replace(ANCHOR, ANCHOR + line))
    print(f"threshold {arguments[1]}: patched {target}")


if __name__ == "__main__":
    main(sys.argv[1:])
