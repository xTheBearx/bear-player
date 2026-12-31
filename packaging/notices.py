"""Write THIRD-PARTY.txt: whose work Bear Player contains or refers to.

Run it after changing dependencies. Needs their sources (`cargo fetch`)."""
from pathlib import Path
import argparse
import json
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--check", action="store_true")
args = parser.parse_args()

root = Path(__file__).resolve().parents[1]
TARGETS = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
]
START = """Third-party notices for Bear Player

Bear Player is free software under the GNU General Public License, version 3.
See LICENSE. This file names the work of others that it contains or
refers to. It is written by packaging/notices.py.
\n
FFmpeg and x264
===============

Tables of numbers in Bear Player were transcribed from FFmpeg and x264, and
some of its decoders were written with the source code of FFmpeg as a
reference. DECODERS.md, "Numerical data and references", says which. No code
of either program is linked.

FFmpeg (https://ffmpeg.org) is licensed under the GNU Lesser General Public
License, version 2.1 or later. The files that were used are

    Copyright (c) 2000-2003 Fabrice Bellard
    Copyright (c) 2001 Juan J. Sierralta P
    Copyright (c) 2001-2013 Michael Niedermayer
    Copyright (c) 2002 Francois Revol
    Copyright (c) 2002-2008 The FFmpeg Project
    Copyright (c) 2003, 2004 Roman Shaposhnik
    Copyright (c) 2004 Benjamin Zores
    Copyright (c) 2004 Gildas Bazin
    Copyright (c) 2004 Maarten Daniels
    Copyright (c) 2005-2006 Oded Shimon
    Copyright (c) 2006 Aurelien Jacobs
    Copyright (c) 2006 Benjamin Larsson
    Copyright (c) 2006 Daniel Maas
    Copyright (c) 2006, 2007 Konstantin Shishkov
    Copyright (c) 2006-2007 Maxim Gavrilov
    Copyright (c) 2006-2008 Baptiste Coudurier
    Copyright (c) 2006, 2007 SmartJog S.A.
    Copyright (c) 2006-2011 Xvid Solutions GmbH
    Copyright (c) 2007 Loren Merritt
    Copyright (c) 2008 GUCAS, Zhentan Feng
    Copyright (c) 2008-2009 Robert Swain
    Copyright (c) 2010 Alex Converse
    Copyright (c) 2010 David Conrad
    Copyright (c) 2010 Fiona Glaser
    Copyright (c) 2010 Mans Rullgard
    Copyright (c) 2010 Ronald S. Bultje
    Copyright (c) 2010-2011 Elvis Presley
    Copyright (c) 2010-2011 Maxim Poliakovski
    Copyright (c) 2011 MirriAd Ltd
    Copyright (c) 2012 Daniel Kang
    Copyright (c) 2014 Peter Ross
    Copyright (c) 2015 Andreas Cadhalpun
    Copyright (c) 2015 Christophe Gisquet
    Copyright (c) 2016 foo86

x264 (https://www.videolan.org/developers/x264.html) is licensed under the GNU
General Public License, version 2 or later. The file that was used is

    Copyright (C) 2003-2024 x264 project
    Authors: Laurent Aimar, Loren Merritt
\n
Rust standard library
=====================

Copyright (c) The Rust Project Contributors. Licensed under the MIT license or
the Apache License, version 2.0. See https://github.com/rust-lang/rust.
"""


def title(text):
    return f"\n\n{text}\n{'=' * len(text)}\n\n"


def read(path):
    return (
        "\n".join(
            line.rstrip() for line in path.read_text().strip().splitlines()
        )
        + "\n"
    )


def cargo(*words):
    return subprocess.check_output(
        ["cargo", *words, "--locked"], cwd=root, text=True
    )


packages = {
    (p["name"], p["version"]): p
    for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]
}
used = set()
for t in TARGETS:
    for line in cargo(
        "tree", "-e", "normal", "--prefix", "none", "--target", t
    ).splitlines():
        name, version = line.split()[:2]
        used.add((name, version.removeprefix("v")))
out = START
for font in ["Inter", "JetBrains"]:
    out += title(font) + read(root / "data/fonts" / f"OFL-{font}.txt")
for name, version in sorted(used):
    p = packages[name, version]
    folder = Path(p["manifest_path"]).parent
    if folder == root:
        continue
    files = [
        f
        for f in sorted(folder.iterdir())
        if f.is_file() and f.name.upper().startswith(("LICENSE", "COPYING"))
    ]
    # The sibling crates share the repository license. The registry
    # archive for the stdlib wrapper omits the file at the project root.
    if name == "alloc-stdlib" and not files:
        sibling = next(
            a for a in packages.values()
            if a["name"] == "alloc-no-stdlib"
            and a["repository"] == p["repository"]
            and a["license"] == p["license"]
        )
        files = [Path(sibling["manifest_path"]).parent / "LICENSE"]
    # The five adapters share AccessKit's project-level license.
    # Upstream revision f3026222559c7f5f46d8f25cb7404de68eb149f0.
    if p["repository"] == "https://github.com/AccessKit/accesskit":
        assert "MIT" in p["license"]
        if name != "accesskit":
            out += title(f"{name} {version}") + "See AccessKit above.\n"
            continue
        files = [root / "packaging/licenses/accesskit-MIT.txt"]
    # Of several licenses to choose from, the shortest is enough.
    short = [f for f in files if "MIT" in f.name.upper()] or files
    if "AND" in p["license"]:
        short = files
    out += title(f"{name} {version}") + f"License: {p['license']}\n"
    for f in short:
        out += "\n" + read(f)
    if name != "sdl2-sys":
        assert short, f"{name} has no license file"
    else:
        out += "\nPart of the project of sdl2, whose license stands above.\n"
        for part, file in [
            (
                "SDL, included in the Windows version and the Linux packages",
                "LICENSE.txt",
            ),
            ("HIDAPI, part of SDL", "src/hidapi/LICENSE-bsd.txt"),
            (
                "Conversion of YUV pictures, part of SDL",
                "src/video/yuv2rgb/LICENSE",
            ),
        ]:
            out += title(part) + read(folder / "SDL" / file)
destination = root / "THIRD-PARTY.txt"
if args.check:
    if destination.read_bytes() != out.encode("utf-8"):
        raise SystemExit("Regenerate THIRD-PARTY.txt with packaging/notices.py")
else:
    destination.write_bytes(out.encode("utf-8"))
