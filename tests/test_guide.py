"""Check local targets and anchors after moving documentation or menus."""

import re
import unittest
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]


def references(doc):
    for line in doc.read_text(encoding="utf-8").splitlines():
        yield from re.findall(r'\]\(([^) ]+)\)', line)
        yield from re.findall(r'^\[.+?\]: (\S+)', line)
        yield from re.findall(r'<img src="([^"]+)"', line)


def headings(path):
    text = path.read_text(encoding="utf-8")
    for heading in re.findall(r"^#+ (.+)$", text, re.M):
        plain = re.sub(r"[^\w -]", "", heading.lower())
        yield plain.replace(" ", "-")


class Documentation(unittest.TestCase):
    def check_reference(self, guide, ref):
        path, _, anchor = unquote(ref).partition("#")
        target = guide.parent / path if path else guide
        self.assertTrue(target.exists(), ref)
        if anchor:
            self.assertIn(anchor, set(headings(target)))

    def test_local_links(self):
        guides = list(ROOT.glob("*.md")) + list((ROOT / "docs").glob("*.md"))
        for guide in guides:
            for ref in references(guide):
                if "://" in ref:
                    continue
                with self.subTest(guide=guide.name, ref=ref):
                    self.check_reference(guide, ref)

    def test_user_guide_order(self):
        text = (ROOT / "README.md").read_text(encoding="utf-8")
        headings = (
            "## Installation", "## Getting started", "## Playback",
            "## Protection against", "## Safety and privacy",
            "## More information", "## License",
        )
        positions = [text.index(name) for name in headings]
        self.assertEqual(positions, sorted(positions))
        self.assertIn("[protection]", text[positions[0]:positions[1]])
        self.assertIn("docs/HELP.md#all-keys", text)

    def test_installer_document_paths(self):
        setup = ROOT / "packaging/windows.iss"
        script = setup.read_text(encoding="utf-8")
        for path in (
            "docs/DECODERS.md", "docs/HELP.md", "docs/ROADMAP.md",
            "docs/STANDARDS.md", "docs/images/player-dark.png",
            "packaging/icon.png",
        ):
            name = Path(path)
            folder = str(name.parent).replace("/", "\\")
            entry = f'{name.name}"; DestDir: "{{app}}\\{folder}"'
            self.assertIn(entry, script)
