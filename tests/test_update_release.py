"""Check final checksum filenames and the installer version source."""

import hashlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class DeliveryTests(unittest.TestCase):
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
