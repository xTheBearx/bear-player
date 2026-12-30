"""Build the source index from opening descriptions and check its freshness."""

import argparse
import ast
import html
import re
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
MARK = "<!-- source index -->"
SUFFIXES = {".cpp", ".h", ".py", ".rs", ".ps1", ".sh"}
SKIP = {".git", ".ruff_cache", ".venv", "target", "__pycache__"}
# The calibration output must stay identical to the measurements.
GENERATED = {
    "src/generated/wmavoice_residual.rs": "Calibrated WMA Voice residuals.",
    "src/generated/wmavoice_adaptive.rs": "WMA Voice adaptive excitation.",
    "src/generated/wmavoice_tables.rs": "WMA Voice spectral codebooks.",
}


def sources(root):
    """Include new files in a working tree, even before they are staged."""
    for path in sorted(root.iterdir()):
        if path.is_symlink() or path.name in SKIP:
            continue
        if path.is_dir():
            yield from sources(path)
        elif path.suffix in SUFFIXES:
            yield path


def opening(text, suffix):
    """Read a real opening docstring or contiguous comment paragraph."""
    if suffix == ".py":
        doc = ast.get_docstring(ast.parse(text))
        if doc:
            return doc.split("\n\n", 1)[0].replace("\n", " ")
    lines = text.strip().splitlines()
    if lines and lines[0].startswith("#!/"):
        lines.pop(0)
    words = []
    for line in lines:
        comment = re.match(r"^(?://[/!]?|#)\s+(.+)", line)
        if not comment:
            break
        words.append(comment[1].strip())
    return " ".join(words)


def description(path, relative):
    if relative in GENERATED:
        return GENERATED[relative]
    text = opening(path.read_text(encoding="utf-8-sig"), path.suffix)
    if not text.strip():
        raise ValueError(f"Missing opening description in {relative}")
    return re.split(r"(?<=[.!?])\s+", text.strip(), maxsplit=1)[0]


def render(root, original):
    if original.count(MARK) != 1:
        raise ValueError("Expected exactly one source index marker")
    manual = original.split(MARK)[0]
    rows = [manual + MARK, "", "| File | Responsibility |", "|---|---|"]
    for path in sources(root):
        relative = path.relative_to(root).as_posix()
        summary = html.escape(description(path, relative), quote=False)
        summary = summary.replace("|", "&#124;")
        rows.append(f"| [`{relative}`](../{quote(relative)}) | {summary} |")
    return "\n".join(rows) + "\n"


def check(root=ROOT, write=False):
    """Fail on a stale index unless regeneration was explicitly requested."""
    path = root / "docs" / "CODE-MAP.md"
    original = path.read_text(encoding="utf-8")
    current = render(root, original)
    if write:
        path.write_text(current, encoding="utf-8", newline="\n")
    elif current != original:
        raise ValueError("Stale code map. Run python tools/code_map.py --write")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    try:
        check(write=parser.parse_args().write)
    except ValueError as problem:
        parser.error(str(problem))
