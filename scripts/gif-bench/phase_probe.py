#!/usr/bin/env python3
# Diagnostic only: patches GifPlayback.kt in a temporary copy, never in a git checkout.
# Usage: python3 scripts/gif-bench/phase_probe.py <temp-root> grid|frame|epoch
import sys
from pathlib import Path

SOURCE = "kotlin/ui/src/main/kotlin/com/noma4i/medialayer/ui/GifPlayback.kt"

START = """    anchorAt = SystemClock.uptimeMillis()
    GifClock.add(this)
"""

# New infinite 1x starts only: no resume, replay, finite plays or other rate.
FIRST_START = "anchorPosition == 0.0 && plays == null && shownTick == 0L && rate == 1.0"

# Rounds the anchor to the nearest grid line, a shift of at most 10 ms.
GRID_START = f"""    anchorAt = SystemClock.uptimeMillis()
    if ({FIRST_START}) {{
      val grid = if (timeline.frameEnds.all {{ it % 20L == 0L }}) 20L else 10L
      anchorAt = (anchorAt + grid / 2) / grid * grid
    }}
    GifClock.add(this)
"""

# Starts up to 11 ms after the first one of a group share its time.
FRAME_START = f"""    anchorAt = SystemClock.uptimeMillis()
    if ({FIRST_START}) anchorAt = GifClock.epochFor(anchorAt)
    GifClock.add(this)
"""

# NOT production: rounds the anchor to the nearest multiple of the uniform frame delay, so the first-frame dwell
# may shift by up to half a delay. It only estimates the cost ceiling of fully grouped starts.
EPOCH_START = f"""    anchorAt = SystemClock.uptimeMillis()
    if ({FIRST_START}) {{
      val delay = timeline.frameEnds[0]
      if (timeline.frameEnds.indices.all {{ timeline.frameEnds[it] == delay * (it + 1) }}) {{
        val before = anchorAt
        anchorAt = (before + delay / 2) / delay * delay
        android.util.Log.i("GifPhase", "before=$before after=$anchorAt delay=$delay")
      }}
    }}
    GifClock.add(this)
"""

ADD = """  fun add(playback: GifPlayback) {
"""

EPOCH = """  private var epoch = 0L

  fun epochFor(now: Long): Long {
    if (now - epoch > 11L) epoch = now
    return epoch
  }

"""

MODES = {
    "grid": [(START, GRID_START)],
    "frame": [(START, FRAME_START), (ADD, EPOCH + ADD)],
    "epoch": [(START, EPOCH_START)],
}


def main(arguments):
    if len(arguments) != 2 or arguments[1] not in MODES:
        sys.exit("usage: phase_probe.py <temp-root> grid|frame|epoch")
    root = Path(arguments[0]).resolve()
    if any((place / ".git").exists() for place in (root, *root.parents)):
        sys.exit(f"refused: {root} is inside a git checkout")
    target = (root / SOURCE).resolve()
    if not target.is_relative_to(root) or not target.is_file():
        sys.exit(f"refused: no {SOURCE} inside {root}")
    text = target.read_text()
    for old, _ in MODES[arguments[1]]:
        if text.count(old) != 1:
            sys.exit(f"refused: expected 1 match, found {text.count(old)}: {old.strip()}")
    for old, new in MODES[arguments[1]]:
        text = text.replace(old, new)
    target.write_text(text)
    print(f"{arguments[1]}: patched {target}")


if __name__ == "__main__":
    main(sys.argv[1:])
