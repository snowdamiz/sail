import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image


CHECK = Path(__file__).with_name("gpui") / "region-parity.py"


class RegionParityTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.baseline = self.root / "baseline.png"
        self.candidate = self.root / "candidate.png"
        self.spec = self.root / "spec.json"
        self.image = Image.new("RGBA", (16, 16), (80, 80, 80, 255))
        self.image.save(self.baseline)
        self.image.save(self.candidate)
        self.surface = "workspace"
        self.viewport = {"width": 8, "height": 8}
        self.regions = [
            {"id": "terminal", "rect": {"x": 1, "y": 1, "width": 2, "height": 2}},
            {"id": "sidebar", "rect": {"x": 4, "y": 1, "width": 2, "height": 2}},
        ]

    def run_audit(self, name="audit"):
        self.spec.write_text(json.dumps({
            "surface": self.surface,
            "viewport": self.viewport,
            "components": self.regions,
        }))
        return subprocess.run(
            [sys.executable, str(CHECK), str(self.baseline), str(self.candidate),
             "--spec", str(self.spec), "--out", str(self.root / name)],
            capture_output=True, text=True, check=False,
        )

    def test_identical_frame_and_regions_pass(self):
        result = self.run_audit()
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertTrue(report["pass"])
        self.assertEqual(report["frame"]["differentPixels"], 0)
        self.assertEqual([r["differentPixels"] for r in report["regions"]], [0, 0])
        with Image.open(report["regions"][0]["comparison"]) as comparison:
            self.assertEqual(comparison.size, (12, 4))

    def test_one_pixel_in_region_fails_exact_gate(self):
        self.image.putpixel((2, 2), (81, 80, 80, 255))
        self.image.save(self.candidate)
        result = self.run_audit()
        self.assertEqual(result.returncode, 1, result.stderr)
        report = json.loads(result.stdout)
        self.assertFalse(report["pass"])
        self.assertEqual(report["frame"]["differentPixels"], 1)
        self.assertEqual([r["differentPixels"] for r in report["regions"]], [1, 0])

    def test_pixel_outside_captured_regions_still_fails(self):
        self.image.putpixel((0, 0), (80, 80, 80, 254))
        self.image.save(self.candidate)
        result = self.run_audit()
        self.assertEqual(result.returncode, 1, result.stderr)
        report = json.loads(result.stdout)
        self.assertEqual(report["frame"]["differentPixels"], 1)
        self.assertEqual([r["differentPixels"] for r in report["regions"]], [0, 0])

    def test_empty_regions_rejected(self):
        self.regions = []
        result = self.run_audit()
        self.assertEqual(result.returncode, 2)
        self.assertIn("at least one", result.stderr)

    def test_offscreen_region_rejected(self):
        self.regions[0]["rect"]["width"] = 10
        result = self.run_audit()
        self.assertEqual(result.returncode, 2)
        self.assertIn("outside the viewport", result.stderr)

    def test_different_dimensions_rejected(self):
        Image.new("RGB", (8, 8)).save(self.candidate)
        result = self.run_audit()
        self.assertEqual(result.returncode, 2)
        self.assertIn("dimensions differ", result.stderr)

    def test_unnamed_surface_rejected(self):
        for index, name in enumerate(("", None, " ")):
            self.surface = name
            result = self.run_audit(f"invalid-{index}")
            self.assertEqual(result.returncode, 2)
            self.assertIn("named surface", result.stderr)

    def test_fractional_scale_does_not_expand_beyond_frame(self):
        self.viewport = {"width": 25, "height": 25}
        self.regions = [{"id": "frame", "rect": {"x": 0, "y": 0, "width": 25, "height": 25}}]
        image = Image.new("RGBA", (7, 7))
        image.save(self.baseline)
        image.save(self.candidate)
        result = self.run_audit()
        self.assertEqual(result.returncode, 0, result.stderr)
        region = json.loads(result.stdout)["regions"][0]
        self.assertEqual(region["rect"], [0, 0, 7, 7])
        self.assertEqual(region["totalPixels"], 49)


if __name__ == "__main__":
    unittest.main()
