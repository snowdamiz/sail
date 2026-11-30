#!/usr/bin/env python3
"""Assemble ordered native terminal tiles without a display-profile conversion."""

import argparse
import math
from pathlib import Path

from PIL import Image


def assemble(raw, count, out):
    width, height = 256, 192
    tile_bytes = width * height * 4
    data = raw.read_bytes()
    if count <= 0 or len(data) != count * tile_bytes:
        raise ValueError("Unexpected native terminal raster dimensions")
    canvas = Image.new("RGBA", (width * 4, height * math.ceil(count / 4)), (8, 8, 8, 255))
    for index in range(count):
        tile = Image.frombytes(
            "RGBA", (width, height),
            data[index * tile_bytes:(index + 1) * tile_bytes], "raw", "BGRA",
        )
        if tile.getchannel("A").getextrema() != (255, 255):
            raise ValueError("Terminal canvas must be opaque")
        canvas.paste(tile, (index % 4 * width, index // 4 * height))
    canvas.save(out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("count", type=int)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    assemble(args.raw, args.count, args.out)
