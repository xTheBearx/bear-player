"""Verify the files and desktop tools available to an installed README."""

import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path, PureWindowsPath
from urllib.parse import unquote

from test_guide import headings, references

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ("dpkg", "dpkg-deb", "readelf")


def local_links(readme):
    for ref in references(readme):
        path = unquote(ref).partition("#")[0]
        if path and "://" not in path:
            yield path


def package(folder):
    """Build with a small ELF placeholder, leaving Cargo outputs alone."""
    for name in ("Cargo.toml", "LICENSE", "README.md", "THIRD-PARTY.txt"):
        shutil.copy(ROOT / name, folder)
    for name in ("docs", "packaging"):
        shutil.copytree(ROOT / name, folder / name)
    release = folder / "target/release"
    release.mkdir(parents=True)
    shutil.copy("/bin/true", release / "bear-player")
    subprocess.run(
        [sys.executable, "packaging/linux.py"], cwd=folder, check=True
    )
    deb, = release.glob("*.deb")
    return deb


class InstalledGuide(unittest.TestCase):
    @unittest.skipUnless(
        sys.platform == "linux" and all(map(shutil.which, TOOLS)),
        "Needs Debian packaging tools",
    )
    def test_linux_dependencies_and_installed_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            deb = package(folder)
            command = ["dpkg-deb", "--field", deb, "Depends"]
            deps = subprocess.check_output(command, text=True)
            installed = folder / "installed"
            subprocess.run(["dpkg-deb", "-x", deb, installed], check=True)
            guide = installed / "usr/share/doc/bear-player"
            self.assertIn("xdg-utils", [d.strip() for d in deps.split(",")])
            for ref in local_links(guide / "README.md"):
                with self.subTest(ref=ref):
                    self.assertTrue((guide / ref).exists())

    def test_github_guide_links_point_at_existing_sources(self):
        root = "https://github.com/xTheBearx/bear-player/"
        destinations = set()
        for ref in references(ROOT / "README.md"):
            if not ref.startswith((root + "tree/main/", root + "blob/main/")):
                continue
            path = unquote(ref.split("/main/", 1)[1])
            destinations.add(path)
            name, _, anchor = path.partition("#")
            source = ROOT / name
            with self.subTest(ref=ref):
                self.assertTrue(source.exists())
                if anchor:
                    self.assertIn(anchor, set(headings(source)))
        self.assertIn("DEVELOPMENT.md#custom-controls", destinations)
        self.assertIn("changes", destinations)

    def test_windows_installed_links(self):
        script = (ROOT / "packaging/windows.iss").read_text("utf8")
        files = set()
        entries = (
            r'Source: "([^"]+)"; DestDir: "\{app\}([^"]*)"'
            r'(?:; DestName: "([^"]+)")?'
        )
        for source, directory, rename in re.findall(entries, script):
            filename = rename or PureWindowsPath(source).name
            path = PureWindowsPath(directory.lstrip("\\"), filename)
            files.add(path.as_posix())
        self.assertIn("README.md", files)
        for ref in local_links(ROOT / "README.md"):
            with self.subTest(ref=ref):
                self.assertIn(ref, files)


if __name__ == "__main__":
    unittest.main()
