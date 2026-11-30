#!/usr/bin/env python3
import argparse
import json
import math
import subprocess
import sys
from pathlib import Path

from PIL import Image


PIXEL_CHECK = Path(__file__).with_name("compare-pixels.py")


def load_regions(spec, size):
    surface = spec["surface"]
    if not isinstance(surface, str) or not surface.strip():
        raise ValueError("Expected a named surface")
    viewport = spec["viewport"]
    width, height = (viewport[key] for key in ("width", "height"))
    if any(type(value) is not int or value <= 0 for value in (width, height)):
        raise ValueError("Expected positive integer viewport dimensions")
    scale = size[0] / width
    if scale != size[1] / height:
        raise ValueError("Screenshot and style viewport have different aspect ratios")
    components = spec["components"]
    if not isinstance(components, list) or not components:
        raise ValueError("Expected at least one captured component region")
    regions = []
    for component in components:
        name = component["id"]
        if not isinstance(name, str) or not name.strip():
            raise ValueError("Expected a named component")
        rect = component["rect"]
        x, y, w, h = (rect[key] for key in ("x", "y", "width", "height"))
        if any(type(v) not in (float, int) or not math.isfinite(v) for v in (x, y, w, h)):
            raise ValueError(f"{name}: invalid rectangle")
        if x < 0 or y < 0 or w <= 0 or h <= 0 or x + w > width or y + h > height:
            raise ValueError(f"{name}: rectangle outside the viewport")
        box = (
            math.floor(x * size[0] / width),
            math.floor(y * size[1] / height),
            min(size[0], math.ceil((x + w) * size[0] / width)),
            min(size[1], math.ceil((y + h) * size[1] / height)),
        )
        regions.append((name, box))
    return regions


def audit(baseline, candidate, spec_path, output):
    with Image.open(baseline) as left_image, Image.open(candidate) as right_image:
        left = left_image.convert("RGBA")
        right = right_image.convert("RGBA")
    if left.size != right.size:
        raise ValueError(f"Screenshot dimensions differ: {left.size} != {right.size}")
    spec = json.loads(spec_path.read_text(encoding="utf-8"))
    regions = load_regions(spec, left.size)
    output.mkdir(parents=True)
    diff_path = output / "frame-diff.png"
    check = subprocess.run(
        [sys.executable, str(PIXEL_CHECK), "compare", str(baseline), str(candidate),
         "--diff", str(diff_path)],
        capture_output=True, text=True, check=False,
    )
    if check.returncode not in (0, 1):
        raise ValueError(check.stderr.strip() or "Pixel comparison failed")
    frame = json.loads(check.stdout)
    results = []
    with Image.open(diff_path) as diff:
        for index, (name, box) in enumerate(regions, 1):
            a, b, delta = (image.crop(box) for image in (left, right, diff))
            changed = delta.getchannel("A").histogram()[255]
            comparison = Image.new("RGBA", (a.width * 3, a.height), (34, 34, 34, 255))
            for column, crop in enumerate((a, b, delta)):
                comparison.alpha_composite(crop, (column * a.width, 0))
            artifact = output / f"region-{index:03}.png"
            comparison.save(artifact)
            results.append({
                "id": name, "rect": box, "differentPixels": changed,
                "totalPixels": a.width * a.height, "comparison": str(artifact),
            })
    result = {
        "surface": spec["surface"],
        "pass": frame["differentPixels"] == 0,
        "frame": frame,
        "regions": results,
    }
    (output / "report.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    return result


def main():
    parser = argparse.ArgumentParser(description="Audit exact pixels in the full frame and every captured region.")
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--spec", required=True, type=Path, help="Incumbent extractElectronStyleSpec JSON")
    parser.add_argument("--out", required=True, type=Path, help="New evidence directory")
    args = parser.parse_args()
    try:
        result = audit(args.baseline, args.candidate, args.spec, args.out)
        print(json.dumps(result))
        return int(not result["pass"])
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    sys.exit(main())
