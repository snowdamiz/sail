#!/usr/bin/env python3
"""Extract a fixed owned viewport from stable macOS captures in canonical sRGB."""

import argparse
from io import BytesIO
from pathlib import Path

from PIL import Image, ImageCms, ImageChops


def capture(path, size, rect):
    with Image.open(path) as image:
        if image.size != size:
            return None
        profile = image.info.get("icc_profile")
        if not profile:
            raise ValueError(f"{path}: native display capture has no ICC profile")
        image = ImageCms.profileToProfile(
            image.convert("RGBA"),
            ImageCms.getOpenProfile(BytesIO(profile)),
            ImageCms.createProfile("sRGB"),
            outputMode="RGBA",
        )
        return image.crop(rect)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--size", type=int, nargs=2, required=True)
    parser.add_argument("--rect", type=int, nargs=4, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("captures", type=Path, nargs="+")
    args = parser.parse_args()
    width, height = args.size
    x, y, right, bottom = args.rect
    if not (0 <= x < right <= width and 0 <= y < bottom <= height):
        parser.error("Viewport must lie inside the expected native window")
    previous = None
    for path in args.captures:
        current = capture(path, tuple(args.size), tuple(args.rect))
        if current is not None and previous is not None and ImageChops.difference(
            current, previous
        ).getbbox(alpha_only=False) is None:
            current.save(args.out)
            return
        previous = current
    parser.error("No consecutive, exact, correctly sized native viewport captures")


if __name__ == "__main__":
    main()
