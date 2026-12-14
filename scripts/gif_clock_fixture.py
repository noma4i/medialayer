#!/usr/bin/env python3
"""Synthetic clock GIF for GifClockDeviceTest.

Usage: gif_clock_fixture.py PATH WIDTH HEIGHT DELAYS_MS [NOISE_DENSITY]
The center marker is red, green, blue, yellow by quarter of the normalized loop time.
"""

import os
import random
import sys

from PIL import Image

SHADES = 8
MARKERS = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0)]
NOISE = [(16, 16, 16), (80, 80, 80), (176, 176, 176), (240, 240, 240)]


def normalized(delay_ms):
    return 100 if delay_ms < 20 else delay_ms


def palette():
    grays = [(40 + 24 * i,) * 3 for i in range(SHADES)]
    flat = [channel for color in grays + MARKERS + NOISE for channel in color]
    return flat + [0] * (768 - len(flat))


def frame(width, height, index, quarter, density, rng):
    pixels = bytearray(((x + y) // 8 + index) % SHADES for y in range(height) for x in range(width))
    for _ in range(int(width * height * density)):
        pixels[rng.randrange(width * height)] = SHADES + len(MARKERS) + rng.randrange(len(NOISE))
    side = max(1, min(width, height) // 2)
    left = (width - side) // 2
    top = (height - side) // 2
    for y in range(top, top + side):
        pixels[y * width + left:y * width + left + side] = bytes([SHADES + quarter]) * side
    image = Image.frombytes("P", (width, height), bytes(pixels))
    image.putpalette(palette())
    return image


def main(argv):
    if len(argv) not in (5, 6):
        sys.exit(__doc__)
    path, width, height = argv[1], int(argv[2]), int(argv[3])
    delays = [int(value) for value in argv[4].split(",")]
    density = float(argv[5]) if len(argv) == 6 else 0.0
    if width < 1 or height < 1 or len(delays) < 2 or any(d < 0 or d % 10 for d in delays) or not 0 <= density <= 1:
        sys.exit("width, height >= 1; 2+ delays, each a multiple of 10 ms; density in 0..1")

    total = sum(normalized(d) for d in delays)
    rng = random.Random(1)
    frames = []
    start = 0
    for index, delay in enumerate(delays):
        middle = start + normalized(delay) / 2
        frames.append(frame(width, height, index, min(3, int(middle * 4 / total)), density, rng))
        start += normalized(delay)
    frames[0].save(path, format="GIF", save_all=True, append_images=frames[1:], duration=delays, loop=0, optimize=False, disposal=1)

    with Image.open(path) as written:
        read = []
        for index in range(written.n_frames):
            written.seek(index)
            read.append(written.info.get("duration", 0))
        print(f"width={written.width} height={written.height} frames={written.n_frames} delaysMs={','.join(map(str, read))} bytes={os.path.getsize(path)}")
    if read != delays:
        sys.exit("written delays differ from the requested delays")


if __name__ == "__main__":
    main(sys.argv)
