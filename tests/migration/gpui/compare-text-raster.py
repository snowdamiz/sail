#!/usr/bin/env python3
"""Compare the selected GPUI rasterizer directly with isolated Electron glyphs."""

import argparse
import json
from pathlib import Path

from PIL import Image, ImageChops


def compare(reference, masks, out, canvas=False):
    metadata = json.loads((reference / "cells.json").read_text())
    if metadata.get("font") == "system":
        fonts = metadata["fonts"]
        weight = metadata.get("weight", 400)
        assert len(fonts) == 1 and fonts[0]["familyName"] == ".SF NS" and not fonts[0]["isCustomFont"] and fonts[0]["postScriptName"].startswith(".SFNS-Regular"), "Electron must resolve the macOS system variable font"
        if weight != 400:
            assert fonts[0]["postScriptName"].endswith(f"_wght{weight << 16:X}"), "Electron must resolve the requested system font weight"
    else:
        assert metadata["fonts"] == [
            {"familyName": "Menlo", "glyphCount": 1, "isCustomFont": False,
             "postScriptName": "Menlo-Regular"}
        ], "Electron must resolve the same Menlo font"
    reference_image = Image.open(reference / ("canvas-masks.png" if canvas else "electron.png")).convert("RGB")
    expected_height = 128 if canvas else metadata["height"] * 2
    assert reference_image.size == (metadata["width"] * 2, expected_height)
    rasters = json.loads(masks.read_text())
    selected = max(row["dilation"] for row in rasters)
    by_glyph = {
        (row["character"], row["subpixel"]): row
        for row in rasters
        if row["dilation"] == selected
    }
    candidate = Image.new("L", reference_image.size)
    baseline = Image.new("L", reference_image.size)
    receipts = []
    for cell in metadata["cells"]:
        if (cell["smoothing"] != "antialiased" or cell["color"] != "#ffffff"
                or cell.get("background", "#000000") != "#000000"):
            continue
        x, y = cell["x"] * 2, cell["y"] * 2
        region = reference_image.crop((x, y, x + 64, y + 64))
        red, green, blue = region.split()
        assert ImageChops.difference(red, green).getbbox() is None
        assert ImageChops.difference(red, blue).getbbox() is None
        row = by_glyph[(cell["character"], cell["subpixel"])]
        glyph = Image.frombytes("L", tuple(row["size"]), bytes(row["mask"]))
        # Match the CSS tile origin and measured inline baseline at 2x.
        tile = Image.new("L", (64, 64))
        tile.paste(glyph, (16 + row["origin"][0], round(metadata.get("baseline", 19.5) * 2) + row["origin"][1]))
        diff = ImageChops.difference(red, tile)
        receipts.append({
            "character": cell["character"],
            "subpixel": cell["subpixel"],
            "differentPixels": 64 * 64 - diff.histogram()[0],
        })
        candidate.paste(tile, (x, y))
        baseline.paste(red, (x, y))
    assert len(receipts) == 32, "Expected eight glyphs at four fractional positions"
    out.mkdir()
    baseline.save(out / "electron-mask.png")
    candidate.save(out / "gpui-mask.png")
    ImageChops.difference(baseline, candidate).save(out / "difference.png")
    different = sum(row["differentPixels"] for row in receipts)
    report = {
        "electron": metadata["electron"],
        "chromium": metadata["chromium"],
        "selectedRasterMode": selected,
        "weight": metadata.get("weight", 400),
        "surface": "canvas" if canvas else "dom",
        "differentPixels": different,
        "pass": different == 0,
        "glyphs": receipts,
    }
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"Glyph masks: {sum(row['differentPixels'] == 0 for row in receipts)}/32 exact; "
          f"{different} differing pixels")
    return different == 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--masks", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--canvas", action="store_true")
    args = parser.parse_args()
    raise SystemExit(0 if compare(args.reference, args.masks, args.out, args.canvas) else 1)
