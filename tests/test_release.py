"""Exercise release metadata and verification using local package fixtures."""

import copy
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import release

VERSION = "0.10.0"
TAG = f"v{VERSION}"


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.targets = release.installers(VERSION)

    def test_version_is_single_and_tag_matches_exactly(self):
        package = f'name = "bear-player"\nversion = "{VERSION}"'
        manifest = self.folder / "Cargo.toml"
        manifest.write_text("[package]\n" + package)
        lock = self.folder / "Cargo.lock"
        lock.write_text("[[package]]\n" + package)
        self.assertEqual(release.version(self.folder), VERSION)
        release.check_tag(VERSION, TAG)
        for invalid in [VERSION, "v0.10.1", "v0.10.0-rc", "latest"]:
            with self.assertRaises(ValueError):
                release.check_tag(VERSION, invalid)
        lock.write_text(lock.read_text().replace(VERSION, "0.7.0"))
        with self.assertRaises(ValueError):
            release.version(self.folder)

    def test_candidate_metadata_and_upgrade_order(self):
        rc = "0.6.7-rc.1"
        package = f'name = "bear-player"\nversion = "{rc}"'
        (self.folder / "Cargo.toml").write_text("[package]\n" + package)
        (self.folder / "Cargo.lock").write_text("[[package]]\n" + package)
        release.check_tag(release.version(self.folder), "v" + rc)
        for invalid in ["0.6.7-rc.0", "0.6.7-rc.01", "0.6.7-beta"]:
            self.assertIsNone(release.VERSION.fullmatch(invalid))
        order = ["0.6.6", rc, "0.6.7-rc.10", "0.6.7", "0.6.8-rc.1"]
        self.assertEqual(
            sorted(reversed(order), key=release.version_key), order
        )
        with patch.object(subprocess, "check_output") as read:
            read.side_effect = [
                f"{field}\n"
                for arch in ("amd64", "arm64")
                for field in ("bear-player", arch, "0.6.7~rc.1")
            ]
            release.check_debs(self.folder, rc)

    def test_changes_have_one_order_and_keep_wrapped_lines(self):
        changes = self.folder / "z.md"
        changes.write_text("## New\n\n- A\n  detail\n\n## Changed\n- B")
        (self.folder / "a.md").write_text("## Fixed\n- C\n")
        text = "## New\n\n- A\n  detail\n\n## Changed\n\n- B\n\n## Fixed\n\n- C"
        self.assertEqual(release.notes(self.folder), text)
        for invalid in ["", "## New", "- orphan", "## Other\n- Wrong"]:
            changes.write_text(invalid)
            with self.assertRaises(ValueError):
                release.notes(self.folder)

    def public_files(self):
        for name in release.expected(VERSION):
            (self.folder / name).write_bytes(b"abc")
        fixtures = ROOT / "tests" / "fixtures"
        shutil.copy(fixtures / "update.txt", self.folder / release.SIGNED)
        shutil.copy(fixtures / "update.cer", self.folder / release.CERT)
        lines = [
            f"{release.digest(self.folder / n)}  {n}\n"
            for n in release.expected(VERSION)
        ]
        (self.folder / release.SUMS).write_text("".join(lines))

    @unittest.skipUnless(shutil.which("openssl"), "Needs OpenSSL")
    def test_fixture_signature_and_public_checksums_must_agree(self):
        self.public_files()
        cert = (self.folder / release.CERT).read_bytes()
        hashes = release.hashes(self.folder, VERSION)
        release.signed_update(self.folder, VERSION, hashes, cert)
        for public in [b"", b"another key"]:
            with self.assertRaises(ValueError):
                release.signed_update(self.folder, VERSION, hashes, public)
        hashes[self.targets["linux-arm64"]] = "0" * 64
        with self.assertRaises(ValueError):
            release.signed_update(self.folder, VERSION, hashes, cert)

    @unittest.skipUnless(shutil.which("pwsh"), "Needs PowerShell")
    @unittest.skipUnless(shutil.which("openssl"), "Needs OpenSSL")
    def test_release_pin_and_update_signature_round_trip(self):
        package = ROOT / "packaging"
        self.assertEqual(release.PUBLISHER, package / "Bear-Windows.cer")
        self.assertEqual(release.CERT, "Bear-Player.cer")
        for name in ("update.ps1", "check-publisher.ps1"):
            shutil.copy(package / name, self.folder)
        for name in self.targets.values():
            (self.folder / name).write_bytes(name.encode())
        subprocess.run([
            "pwsh", "-NoProfile", "-NonInteractive", "-File",
            ROOT / "tests" / "sign-update.ps1", self.folder, VERSION,
        ], check=True)
        cert = self.folder / "Bear-Windows.cer"
        shutil.copy(cert, self.folder / release.CERT)
        sums = {
            name: release.digest(self.folder / name)
            for name in self.targets.values()
        }
        release.signed_update(self.folder, VERSION, sums, cert.read_bytes())
        with self.assertRaisesRegex(ValueError, "certificate differs"):
            release.signed_update(
                self.folder, VERSION, sums, release.PUBLISHER.read_bytes()
            )

    def test_reject_installers_that_the_client_cannot_download(self):
        self.public_files()
        path = self.folder / self.targets["windows-x64"]
        with path.open("wb") as stream:
            stream.truncate((256 << 20) + 1)
        with self.assertRaisesRegex(ValueError, "download limit"):
            release.hashes(self.folder, VERSION)

    def test_bad_manifest_and_missing_or_modified_artifacts_fail(self):
        self.public_files()
        names = [*release.expected(VERSION), release.SUMS]
        for name in names:
            with self.subTest(name=name):
                path = self.folder / name
                contents = path.read_bytes()
                path.unlink()
                with self.assertRaises(ValueError):
                    release.hashes(self.folder, VERSION)
                path.write_bytes(contents + b"changed")
                with self.assertRaises(ValueError):
                    release.hashes(self.folder, VERSION)
                path.write_bytes(contents)

    def package(self, arch):
        staging = self.folder / arch
        directory = staging / "DEBIAN"
        directory.mkdir(parents=True)
        (directory / "control").write_text(
            f"Package: bear-player\nVersion: {VERSION}\nArchitecture: {arch}\n"
            "Maintainer: Example <test@example.invalid>\n"
            "Description: Release test package\n"
        )
        output = self.folder / self.targets[f"linux-{arch}"]
        subprocess.run(
            ["dpkg-deb", "--build", staging, output],
            check=True, capture_output=True,
        )

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Needs dpkg-deb")
    def test_alternate_version_binds_package_and_setup_metadata(self):
        for arch in ("amd64", "arm64"):
            self.package(arch)
        setup = self.folder / self.targets["windows-x64"]
        setup.write_bytes(b"example setup")
        stamp = self.folder / (setup.name + ".version")
        stamp.write_text(f"{VERSION}  {release.digest(setup)}\n")
        self.assertEqual(len(release.candidate(self.folder, VERSION)), 3)
        stamp.write_text("0.0.1  unknown\n")
        with self.assertRaises(ValueError):
            release.candidate(self.folder, VERSION)
        amd = self.folder / self.targets["linux-amd64"]
        shutil.copy(amd, self.folder / self.targets["linux-arm64"])
        with self.assertRaises(ValueError):
            release.check_debs(self.folder, VERSION)

    def test_all_target_records_belong_to_one_commit_and_binary(self):
        hashes = dict.fromkeys(self.targets.values(), "0" * 64)
        template = release.evidence(VERSION, "abc", hashes)
        record = copy.deepcopy(template)
        with self.assertRaises(ValueError):
            release.validate_evidence(record, template)
        record["full_check"] = "pass"
        for target in record["targets"].values():
            target.update(dict.fromkeys(release.STEPS, "pass"))
            target.update(system="tested system", previous_version="0.8.1")
        release.validate_evidence(record, template)
        for key in self.targets:
            for status in [*release.STEPS, "sha256", "previous_version"]:
                bad = copy.deepcopy(record)
                bad["targets"][key][status] = "pending"
                with self.assertRaises(ValueError):
                    release.validate_evidence(bad, template)
        record["commit"] = "other"
        with self.assertRaises(ValueError):
            release.validate_evidence(record, template)

    def test_ready_gate_never_reuses_or_moves_a_tag(self):
        for output in [["dirty"], ["", TAG], ["", "", TAG]]:
            with patch.object(release, "git", side_effect=output):
                with self.assertRaises(ValueError):
                    release.fresh(TAG)
        with patch.object(release, "git", return_value="") as git:
            release.fresh(TAG)
        self.assertEqual(git.call_count, 3)


if __name__ == "__main__":
    unittest.main()
