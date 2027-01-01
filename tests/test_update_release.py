"""Check final checksum filenames and the installer version source."""

import hashlib
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class DeliveryTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("pwsh"), "requires PowerShell 7")
    def test_missing_release_secrets_stop_before_packaging(self):
        script = ROOT / "packaging" / "windows.ps1"
        names = ("WINDOWS_CERTIFICATE", "WINDOWS_CERTIFICATE_PASSWORD")
        for present in (None, *names):
            with self.subTest(present=present):
                env = {
                    k: v for k, v in os.environ.items()
                    if k.upper() not in names
                }
                if present:
                    env[present] = "test-only-placeholder"
                result = subprocess.run(
                    ["pwsh", "-NoProfile", "-NonInteractive", "-File",
                     script, "-ReleaseSign"],
                    env=env, capture_output=True, text=True, timeout=30,
                )
                self.assertNotEqual(result.returncode, 0)
                message = "Missing Windows signing certificate"
                self.assertIn(message, result.stderr)
                output = result.stdout + result.stderr
                self.assertNotIn("test-only-placeholder", output)

    @unittest.skipUnless(shutil.which("pwsh"), "requires PowerShell 7")
    def test_provisioning_offline(self):
        script = ROOT / "packaging" / "test-signing-key.ps1"
        subprocess.run(
            ["pwsh", "-NoProfile", "-NonInteractive", "-File", script],
            check=True, timeout=60,
        )

    @unittest.skipUnless(shutil.which("sha256sum"), "GNU checksums needed")
    @unittest.skipUnless(shutil.which("bash"), "Release shell needed")
    def test_release_checklist_uses_the_final_files(self):
        path = ROOT / ".github" / "workflows" / "build.yml"
        workflow = path.read_text(encoding="utf8")
        start = workflow.index('packages+=("$list")')
        stop = workflow.index("python3 tools/release.py", start)
        self.assertLess(stop, workflow.index("gh release upload", start))
        script = """
        packages=(installers/bear-player.exe installers/setup.exe)
        list=installers/bear-player-update.txt
        """ + workflow[start:stop]
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "installers"
            folder.mkdir()
            files = ["bear-player.exe", "setup.exe", "bear-player-update.txt"]
            for name in files:
                (folder / name).write_bytes(name.encode())
            subprocess.run(["bash", "-ec", script], cwd=tmp, check=True)
            manifest = (folder / "SHA256SUMS").read_text()
        expected = [
            f"{hashlib.sha256(name.encode()).hexdigest()}  {name}"
            for name in files
        ]
        self.assertEqual(expected, manifest.splitlines())
        self.assertIn("packages+=(installers/SHA256SUMS)", script)

    def test_signing_secrets_and_pin_are_scoped_to_release(self):
        path = ROOT / ".github" / "workflows" / "build.yml"
        workflow = path.read_text(encoding="utf8")
        before, sign = workflow.split("  sign-windows:\n")
        sign, publish = sign.split("  publish-installers:\n")
        self.assertIn("    types: [published]", before)
        self.assertIn("    environment: release\n", sign)
        self.assertIn("    needs: [test, arm]", sign)
        self.assertIn("    needs: [sign-windows]", publish)
        script = (ROOT / "packaging" / "windows.ps1").read_text("utf8")
        for secret in ("WINDOWS_CERTIFICATE", "WINDOWS_CERTIFICATE_PASSWORD"):
            binding = secret + ": ${{ secrets." + secret + " }}"
            self.assertIn(binding, sign)
            self.assertNotIn(secret, before + publish)
            removed = script.index(f"$env:{secret} = $null")
            self.assertLess(removed, script.index("cargo metadata"))
        self.assertNotIn("BEAR_CERT_SHA256", workflow + script)
        self.assertNotIn("BEAR_PFX", workflow + script)
        check = script.index("check-publisher.ps1")
        self.assertLess(check, script.index("Import-Certificate "))
        self.assertLess(check, script.index("& $tool sign"))
        self.assertIn("refs/tags/v$version", script)
        self.assertIn("TimeStamperCertificate", script)

    @unittest.skipUnless(shutil.which("openssl"), "Needs OpenSSL")
    @unittest.skipUnless(shutil.which("sha256sum"), "GNU checksums needed")
    @unittest.skipUnless(shutil.which("bash"), "Release shell needed")
    def test_publish_rejects_valid_list_with_substituted_certificate(self):
        path = ROOT / ".github" / "workflows" / "build.yml"
        workflow = path.read_text(encoding="utf8")
        start = workflow.index("list=installers/bear-player-update.txt")
        stop = workflow.index('packages+=("$list")', start)
        script = 'version=0.10.0\nRUNNER_TEMP="$PWD"\n' + workflow[start:stop]
        command = ["bash", "-eo", "pipefail", "-c", script]
        fixtures = ROOT / "tests" / "fixtures"
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "installers"
            folder.mkdir()
            pin = Path(tmp) / "packaging" / "Bear-Windows.cer"
            pin.parent.mkdir()
            shutil.copy(fixtures / "update.cer", pin)
            shutil.copy(pin, folder / "Bear-Player.cer")
            name = "bear-player-update.txt"
            shutil.copy(fixtures / "update.txt", folder / name)
            for name in (
                "bear-player-setup.exe", "bear-player_0.10.0_amd64.deb",
                "bear-player_0.10.0_arm64.deb",
            ):
                (folder / name).write_bytes(b"abc")
            subprocess.run(command, cwd=tmp, check=True, capture_output=True)
            shutil.copy(ROOT / "packaging" / pin.name, pin)
            result = subprocess.run(command, cwd=tmp, capture_output=True)
            self.assertNotEqual(result.returncode, 0)

    def test_windows_uses_the_build_version(self):
        package = ROOT / "packaging"
        script = (package / "windows.ps1").read_text(encoding="utf8")
        setup = (package / "windows.iss").read_text(encoding="utf8")
        self.assertIn("/DVersion=$version", script)
        self.assertIn("cargo metadata --locked", script)
        self.assertIn("$installed.DisplayVersion -ne $version", script)
        self.assertIn("Installer version differs", script)
        self.assertIn("#error", setup.split("[Setup]")[0])
        self.assertNotIn("#define Version", setup)


if __name__ == "__main__":
    unittest.main()
