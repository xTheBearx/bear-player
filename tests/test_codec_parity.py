"""Prove the old and new decoder comparison catches output and error changes."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import codec_parity as parity


class ParityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.case = {"name": "example.aac"}
        self.sample = self.root / self.case["name"]
        self.original = bytes(range(256))
        self.sample.write_bytes(self.original)

    def test_variants_keep_container_and_payload_boundary_damage(self):
        samples = list(parity.variants(self.sample))
        data = [path.read_bytes() for path in samples]
        self.assertEqual(data[0], self.original)
        self.assertEqual(data[1], self.original[:12])
        self.assertEqual(data[2], self.original[:86])
        self.assertEqual(data[3][64:80], bytes(16))
        self.assertEqual(data[3][80:], self.original[80:])
        self.assertTrue(all(path.suffix == ".aac" for path in samples))

    def test_every_case_has_a_unique_generator(self):
        registered = [case["name"] for case in parity.compat.CASES]
        self.assertEqual(len(set(parity.CASES)), len(parity.CASES))
        for name in parity.CASES:
            self.assertEqual(registered.count(name), 1, name)

    def test_mismatch_at_any_boundary_fails(self):
        ok = ({"frames": 2}, "picture", "audio")
        changes = [
            ({"frames": 1}, "picture", "audio"),
            ({"error": "damaged"}, None, None),
            (ok[0], None, "audio"),
            (ok[0], "picture", "changed"),
        ]
        with (
            patch.object(parity.compat, "generate", return_value=None),
            patch.object(parity, "decode") as decode,
        ):
            for index, output in enumerate(changes):
                decode.side_effect = [ok, ok] * index + [ok, output]
                with self.subTest(index=index), self.assertRaises(ValueError):
                    parity.compare("old", "new", self.case, self.root)

    def test_refusal_of_the_clean_reference_fails_the_run(self):
        with (
            patch.object(parity.compat, "generate", return_value=None),
            patch.object(parity, "decode", return_value=({"error": 1},)),
            self.assertRaisesRegex(ValueError, "Baseline rejected"),
        ):
            parity.compare("old", "new", self.case, self.root)
