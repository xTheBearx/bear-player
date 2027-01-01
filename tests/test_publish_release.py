"""Check draft publication, upgrade evidence and release links offline."""

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import publish
import release
import upgrade

COMMIT = "abc" * 13 + "0"
TAG = "v0.6.8"


def expected(tag):
    names = [*release.expected(tag[1:]), release.SUMS]
    return {name: ("a" * 64, 2000) for name in names}


def assets(tag):
    return [
        {"name": name, "size": size, "digest": f"sha256:{sha}",
         "browser_download_url": f"{publish.FILES}/{tag}/{name}",
         "state": "uploaded"}
        for name, (sha, size) in expected(tag).items()
    ]


class Service:
    """Record each write separately to assert that failures stop at draft."""

    def __init__(self, tag):
        self.tag = tag
        self.commit = COMMIT
        self.record = None
        self.upload = assets(tag)
        self.writes = []

    def api(self, path, method="GET", data=None, pages=False):
        if path.startswith("commits/"):
            return {"sha": self.commit}
        if pages:
            return [[], [self.record] if self.record else []]
        if method == "POST":
            self.writes.append("draft")
            self.record = {**data, "id": 4, "assets": [], "html_url": "page"}
        elif method == "PATCH":
            self.writes.append("publish")
            self.record.update(data)
        return copy.deepcopy(self.record)

    def send(self, command, check):
        self.writes.append("upload")
        if not check or not self.record["draft"]:
            raise AssertionError("Uploading outside a checked draft")
        if command[:4] != ["gh", "release", "upload", self.tag]:
            raise AssertionError(command)
        self.record["assets"] = self.upload

    def run(self):
        tag = self.tag
        files = expected(tag)
        with patch.object(publish, "api", self.api):
            with patch.object(subprocess, "run", self.send):
                changes = "## Fixed\n\n- A playback fix."
                with patch.object(release, "notes", return_value=changes):
                    publish.publish(tag, COMMIT, Path("installers"), files)


class PublicationTests(unittest.TestCase):
    def test_stable_and_preview_have_all_links_before_publication(self):
        for tag in (TAG, TAG + "-rc.1"):
            service = Service(tag)
            service.run()
            row = service.record
            self.assertEqual(service.writes, ["draft", "upload", "publish"])
            self.assertFalse(row["draft"])
            self.assertEqual(row["prerelease"], tag != TAG)
            self.assertEqual(row["make_latest"], str(tag == TAG).lower())
            self.assertIn("0.6.7", row["body"])
            self.assertIn("Windows or Linux", row["body"])
            self.assertIn("manually once", row["body"])
            self.assertIn("A playback fix", row["body"])
            self.assertEqual(len(expected(tag)), 9)
            for name in expected(tag):
                self.assertIn(f"{publish.FILES}/{tag}/{name}", row["body"])
            with self.assertRaises(ValueError):
                service.run()
            self.assertEqual(len(service.writes), 3)

    def test_draft_links_must_change_to_the_real_tag_at_publication(self):
        files = expected(TAG)
        rows = assets(TAG)
        item = rows[0]
        root = publish.FILES
        name = item["name"]
        item["browser_download_url"] = f"{root}/untagged-abc123/{name}"
        publish.verify_assets(rows, TAG, files, draft=True)
        with self.assertRaises(ValueError):
            publish.verify_assets(rows, TAG, files)
        for suffix in ("untagged-x/../file", f"v0.6.7/{name}",
                       "untagged-abc123/other.exe"):
            item["browser_download_url"] = f"{root}/{suffix}"
            with self.assertRaises(ValueError):
                publish.verify_assets(rows, TAG, files, draft=True)

    def test_draft_body_ignores_only_newline_encoding(self):
        target = {"body": "first\nsecond\n", "draft": True}
        for key in ("name", "tag_name", "prerelease"):
            target[key] = TAG
        actual = {**target, "body": "first\r\nsecond\r\n"}
        publish.verify_draft(actual, target)
        with self.assertRaises(ValueError):
            publish.verify_draft({**actual, "body": "other"}, target)

    def test_failed_upload_leaves_a_retryable_unpublished_draft(self):
        service = Service(TAG)
        service.upload.pop()
        with self.assertRaises(ValueError):
            service.run()
        self.assertEqual(service.writes, ["draft", "upload"])
        self.assertTrue(service.record["draft"])
        service.upload = assets(TAG)
        service.run()
        expected = ["draft", "upload", "upload", "publish"]
        self.assertEqual(service.writes, expected)

    def test_mismatched_tag_or_unrecognized_draft_stops_before_upload(self):
        service = Service(TAG)
        service.commit = "0" * 40
        with self.assertRaises(ValueError):
            service.run()
        service.commit = COMMIT
        service.record = {
            "tag_name": TAG, "name": "Another draft", "draft": True,
        }
        with self.assertRaises(ValueError):
            service.run()
        self.assertEqual(service.writes, [])

    def test_every_remote_asset_must_match_before_draft_can_go_live(self):
        changes = {
            "state": "new", "name": "other", "size": 0,
            "digest": None, "browser_download_url": "https://example.org",
        }
        for field, wrong in changes.items():
            service = Service(TAG)
            service.upload[0][field] = wrong
            with self.assertRaises(ValueError):
                service.run()
            self.assertTrue(service.record["draft"])
            self.assertNotIn("publish", service.writes)
        service = Service(TAG)
        service.upload.append(service.upload[0])
        with self.assertRaises(ValueError):
            service.run()
        self.assertNotIn("publish", service.writes)

    def test_local_extras_never_reach_an_upload(self):
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            for item in [*expected(TAG), "other.exe"]:
                (folder / item).write_bytes(b"a")
            with self.assertRaisesRegex(ValueError, "Unexpected local"):
                publish.verified_files(folder, TAG[1:])


class UpgradeTests(unittest.TestCase):
    def test_previous_packages_have_fixed_digests_and_native_platforms(self):
        systems = [
            ("Windows", "AMD64", "windows-x64"),
            ("Linux", "x86_64", "linux-amd64"),
            ("Linux", "aarch64", "linux-arm64"),
        ]
        for os, cpu, target in systems:
            with patch("platform.system", return_value=os):
                with patch("platform.machine", return_value=cpu):
                    self.assertEqual(upgrade.native_target(), target)
            self.assertRegex(upgrade.DIGESTS[target], "^[a-f0-9]{64}$")
            with tempfile.TemporaryDirectory() as name:
                sample = Path(name) / "fake"
                sample.write_bytes(b"changed")
                download = sample.open("rb")
                with (
                    patch("urllib.request.urlopen", return_value=download),
                    self.assertRaisesRegex(ValueError, "Unexpected"),
                ):
                    upgrade.previous_file(Path(name), target)

    def test_receipts_cover_each_exact_package_on_this_commit(self):
        value = TAG[1:]
        sums = {n: sha for n, (sha, _) in expected(TAG).items()}
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            for key, file in release.installers(value).items():
                row = {
                    "tag": TAG, "commit": COMMIT, "platform": key,
                    "system": "Native", "sha256": sums[file],
                    "previous_version": upgrade.PREVIOUS,
                    **dict.fromkeys(release.STEPS, "pass"),
                }
                path = folder / f"{key}.json"
                path.write_text(json.dumps(row))
            publish.verify_receipts(folder, value, COMMIT, sums)
            path.write_text(json.dumps({**row, "previous_version": "0.6.6"}))
            with self.assertRaises(ValueError):
                publish.verify_receipts(folder, value, COMMIT, sums)
            fields = ("sha256", "commit", "platform", "tag", *release.STEPS)
            for field in fields:
                path.write_text(json.dumps({**row, field: "wrong"}))
                with self.assertRaises(ValueError):
                    publish.verify_receipts(folder, value, COMMIT, sums)
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                publish.verify_receipts(folder, value, COMMIT, sums)


if __name__ == "__main__":
    unittest.main()
