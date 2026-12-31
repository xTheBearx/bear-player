#!/usr/bin/env python3
"""Play damaged files and see that nothing worse than an error happens.

    python3 tests/hostile.py                      a quick check, about a minute
    python3 tests/hostile.py --cases 100000 --jobs 4 --seeds FOLDER

examples/hostile.rs damages small files at random and plays them. The numbers
stand for the same damage each time, so a fault can be looked at again with
--first NUMBER --cases 1. The seeds are the files in tests/fixtures and
tests/graphics, those of the folders given, and some films made by ffmpeg if
it is there, which are long enough to start before all of them is known.
"""

import argparse
import base64
import collections
import concurrent.futures
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
# A case may be stopped by its own watch after 20 seconds.
STEP = 200
AVC = "-c:v libx264 -preset veryfast -bf 2 -g 20"
FILMS = {
    "film.mkv": f"{AVC} -c:a aac",
    "film.ts": f"{AVC} -c:a aac",
    "film.flv": f"{AVC} -c:a aac",
    "film.mpg": "-c:v mpeg2video -b:v 200k -bf 2 -g 12 -c:a mp2",
    "film.avi": "-c:v mpeg4 -bf 2 -g 20 -c:a libmp3lame",
    "film.ogv": "-c:v libtheora -g 20 -c:a libvorbis",
    "film.wmv": "-c:v wmv2 -g 20 -c:a wmav2",
}


def seeds(folder, more):
    found = []
    for p in sorted((ROOT / "tests/fixtures").glob("*.b64")):
        out = folder / p.stem
        out.write_bytes(base64.b64decode(p.read_text()))
        found.append(out)
    for p in sorted((ROOT / "tests/graphics").iterdir()):
        if p.is_file() and not p.name.startswith("speed"):
            found.append(p)
    found += others(folder)
    if shutil.which("ffmpeg"):
        found += films(folder)
    for f in more:
        found += sorted(p for p in pathlib.Path(f).iterdir() if p.is_file())
    return found


def films(folder):
    scene = (
        "-f lavfi -i testsrc2=s=96x64:r=25:d=14 "
        "-f lavfi -i sine=r=44100:d=14 -pix_fmt yuv420p"
    )
    for name, options in FILMS.items():
        command = [
            "ffmpeg",
            "-v",
            "error",
            *scene.split(),
            *options.split(),
            folder / name,
        ]
        subprocess.run(command, check=True)
    return [folder / name for name in FILMS]


def segment(kind, seconds, data):
    head = b"PG" + (90000 * seconds).to_bytes(4, "big") + bytes(4)
    return head + bytes([kind]) + len(data).to_bytes(2, "big") + data


def others(folder):
    """Files that films have beside them or in them."""
    lines = [
        "1\n00:00:00,000 --> 00:00:01,000\nHello <i>you</i>\n\n",
        "2\n00:00:01,500 --> 00:00:02,000\nTwo\n",
    ]
    ass = [
        "[V4+ Styles]",
        "Format: Name,Fontname,Fontsize,PrimaryColour,Outline,Alignment",
        "Style: Talk,Sans,28,&H00FFFF00,2,8",
        "[Events]",
        r"Dialogue: 0,0:00:01.25,0:00:02.50,Talk,,0,0,0,,"
        r"{\\an8\\fs24\\c&H112233&}Hello\\NYou",
    ]
    texts = {
        "a.srt": "".join(lines),
        "a.ass": "\n".join(ass),
        "a.m3u8": (
            "#EXTM3U\n#EXTINF:5,Title\na.mkv\n../b.mkv\n"
            "https://example.com/c.mp4\n"
        ),
        "a.pls": (
            "[playlist]\nFile1=a.mkv\nTitle1=A\n"
            "File2=C:\\b.mkv\nNumberOfEntries=2\n"
        ),
        "a.chapters": "00:01:30.25 Intro\n100 Next\n",
    }
    found = []
    for name, text in texts.items():
        (folder / name).write_text(text)
        found.append(folder / name)
    size = bytes([0, 64, 0, 48])
    sup = [
        segment(
            0x16,
            1,
            size + bytes([0, 0, 0, 128, 0, 0, 1, 0, 1, 0, 0, 0, 3, 0, 2]),
        ),
        segment(0x14, 1, bytes([0, 0, 1, 235, 128, 128, 128])),
        segment(
            0x15,
            1,
            bytes(
                [
                    0,
                    1,
                    0,
                    192,
                    0,
                    0,
                    14,
                    0,
                    8,
                    0,
                    2,
                    0,
                    0x88,
                    1,
                    0,
                    0,
                    0,
                    8,
                    0,
                    0,
                ]
            ),
        ),
        segment(0x80, 1, b""),
        segment(0x16, 3, size + bytes([0, 0, 1, 0, 0, 0, 0])),
        segment(0x80, 3, b""),
    ]
    (folder / "a.sup").write_bytes(b"".join(sup))
    found.append(folder / "a.sup")
    # Captions of a DVD: a picture of two by two in two halves.
    spu = bytes.fromhex(
        "001e00069 0a00000000601033210 "
        "04fff005000001000001 06000400 05ff".replace(
            " ", ""
        )
    )
    sub = folder / "captions"
    sub.mkdir(exist_ok=True)
    pes = bytes([0, 0, 1, 0xBD, 0, len(spu) + 4, 128, 0, 0, 0x20]) + spu
    (sub / "a.sub").write_bytes(pes)
    (sub / "a.idx").write_text(
        "size: 2x2\npalette: 000000, ff0000, 00ff00\nid: en, index: 0\n"
        "timestamp: 00:00:02:500, filepos: 000000000\n"
    )
    found.append(sub / "a.idx")
    fonts = [
        "truetype/dejavu/DejaVuSansMono.ttf",
        "opentype/inter/Inter-Thin.otf",
    ]
    return found + [
        p for f in fonts if (p := pathlib.Path("/usr/share/fonts", f)).exists()
    ]


def run(program, files, first, count, folder):
    """Play the cases and go on after one that ends the program."""
    faults = []
    results = collections.Counter()
    end = first + count
    while first < end:
        work = pathlib.Path(tempfile.mkdtemp(dir=folder))
        command = [program, work, first, end - first, *files]
        got = subprocess.run(
            [str(v) for v in command], capture_output=True, text=True
        )
        case = name = None
        for line in got.stdout.split("\n"):
            if not line:
                continue
            if line.startswith("! "):
                faults.append((case, name, line[2:]))
            elif line.startswith("= "):
                results["played"] += line != "= 0 0"
            elif line.startswith("- "):
                results["refused"] += 1
            else:
                number, name = line.split(" ", 1)
                case = int(number)
        if got.returncode == 0:
            break
        if case is None:
            sys.exit(f"The program did not start: {got.stderr[:500]}")
        lines = got.stderr.strip().splitlines()
        text = next(
            (
                v
                for v in lines
                if "HANG" in v or "MEMORY" in v or "overflow" in v
            ),
            "",
        )
        faults.append((case, name, f"ENDED {got.returncode} {text}"))
        first = case + 1
    return faults, results


def summaries(faults):
    """Keep every slow case reproducible, including its phase timings."""
    groups = collections.defaultdict(list)
    for case, name, text in faults:
        label = f"{case} {pathlib.Path(name).name}"
        if text.startswith("SLOW "):
            yield f"{label} {text}"
            continue
        key = text
        if not text.startswith("PANIC"):
            key = re.sub(r"\d+ (ms|MiB)|SIZE.*", r"\1", text)
        groups[key].append(label)
    for key, cases in sorted(groups.items(), key=lambda g: -len(g[1])):
        some = ", ".join(cases[:4])
        yield f"{len(cases):5} {key}\n      {some}"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cases", type=int, default=3000)
    parser.add_argument("--first", type=int, default=0)
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--seeds", action="append", default=[])
    parser.add_argument("--program", help="a built examples/hostile")
    options = parser.parse_args()
    program = options.program
    if not program:
        build = ["cargo", "build", "--release", "--example", "hostile"]
        subprocess.run(build, cwd=ROOT, check=True)
        program = ROOT / "target/release/examples/hostile"
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        (folder / "seeds").mkdir()
        files = seeds(folder / "seeds", options.seeds)
        faults = []
        results = collections.Counter()
        with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
            last = options.first + options.cases
            work = [
                pool.submit(run, program, files, n, min(STEP, last - n), folder)
                for n in range(options.first, last, STEP)
            ]
            for w in work:
                found, counts = w.result()
                faults += found
                results += counts
    for line in summaries(faults):
        print(line)
    print(
        f"{options.cases} damaged files, {len(files)} seeds: "
        f"{results['played']} played in part, "
        f"{results['refused']} refused, {len(faults)} faults"
    )
    sys.exit(bool(faults))


if __name__ == "__main__":
    main()
