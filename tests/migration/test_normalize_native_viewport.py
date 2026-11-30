import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image, ImageCms


SCRIPT = Path(__file__).parent / "gpui" / "normalize-native-viewport.py"


class NativeViewportTests(unittest.TestCase):
    def test_exact_consecutive_captures_required(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            profile = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
            first = root / "first.png"
            changed = root / "changed.png"
            output = root / "viewport.png"
            image = Image.new("RGBA", (8, 8), (8, 8, 8, 255))
            image.save(first, icc_profile=profile)
            image.putpixel((3, 3), (9, 8, 8, 255))
            image.save(changed, icc_profile=profile)
            command = [
                sys.executable, str(SCRIPT), "--size", "8", "8", "--rect", "2", "2", "6", "6",
                "--out", str(output),
            ]
            failed = subprocess.run([*command, str(first), str(changed)], capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertFalse(output.exists())
            passed = subprocess.run([*command, str(first), str(changed), str(changed)], capture_output=True)
            self.assertEqual(passed.returncode, 0, passed.stderr)
            with Image.open(output) as viewport:
                self.assertEqual(viewport.size, (4, 4))
                self.assertEqual(viewport.getpixel((1, 1)), (9, 8, 8, 255))


if __name__ == "__main__":
    unittest.main()
