from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch


FIXTURE = Path(__file__).parent / "incumbent"
sys.path.insert(0, str(FIXTURE / "linux-chromium"))
import browser_replay


class BrowserReplayTest(unittest.TestCase):
    def test_rejects_a_new_row_during_recovered_capture(self):
        receipt = FIXTURE / "observations/served-chromium-macos/send-once/receipt.json"
        rows = json.loads(receipt.read_text())["runs"][0]["browser"]["ordered"]
        document = {"path": "/fixture/latency-00", "timeOrigin": 10}

        def browser(tool, **inputs):
            if tool != "preview_evaluate":
                return {}
            expression = inputs["expression"]
            if expression == browser_replay.TRANSCRIPT:
                return {"value": deepcopy(rows)}
            if expression == browser_replay.SETTLE:
                return {"value": None}
            return {"value": {"document": document, "profile": {}, "observed": {"title": browser_replay.TITLE}}}

        def snapshot(*args):
            rows.append(deepcopy(rows[-1]))
            return args[-1]

        with (
            patch.object(browser_replay, "Path", return_value=receipt),
            patch.object(browser_replay, "snapshot", side_effect=snapshot),
            self.assertRaisesRegex(AssertionError, "displayed transcript differs from Replay"),
        ):
            browser_replay.capture(
                FIXTURE, browser, {}, "reconnected", document, {}, full_transcript=True,
            )
