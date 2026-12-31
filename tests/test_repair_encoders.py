"""Keep optional encoding separate from independent decoding."""

import os
import unittest
from unittest.mock import patch

import repair
from repair_cases import media


class RepairEncoders(unittest.TestCase):
    def test_optional_build_only_records_the_four_special_cases(self):
        with patch.dict(os.environ, BEAR_REPAIR_EXTRA_FFMPEG="/extra/ffmpeg"):
            extra = [
                name for name, (_, _, _, options) in repair.SEARCH.items()
                if media.encoder_for(options) == "/extra/ffmpeg"
            ]
            self.assertEqual(len(extra), 4)
            self.assertTrue(all(
                name.startswith(("openh264-", "kvazaar-")) for name in extra
            ))
            self.assertEqual(media.encoder_for(["libx264"]), media.FFMPEG)

    def test_probe_uses_the_build_that_records_the_fixture(self):
        jobs = [("search", "openh264-720p"), ("search", "kvazaar-720p")]
        with (
            patch.dict(os.environ, BEAR_REPAIR_EXTRA_FFMPEG="/second"),
            patch.object(repair, "run") as probe,
        ):
            probe.return_value.stdout = "libopenh264 libkvazaar"
            self.assertEqual(repair.available_jobs(jobs), jobs)
            probe.assert_called_once_with(
                "/second", "-hide_banner", "-encoders"
            )

    def test_empty_override_keeps_the_original_encoder(self):
        with patch.dict(os.environ, BEAR_REPAIR_EXTRA_FFMPEG=""):
            for codec in media.EXTRA_CODECS:
                self.assertEqual(media.encoder_for([codec]), media.FFMPEG)
