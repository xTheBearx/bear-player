"""Optional integration tests. FFmpeg only prepares synthetic fixtures."""

import subprocess as sp
import tempfile
from pathlib import Path


def encode(*args):
    sp.run(["ffmpeg", "-loglevel", "error", *args], check=True, cwd=root)


def check(name):
    row = sp.check_output(
        ["cargo", "run", "--quiet", "--example", "check", "--", root / name],
        text=True,
    )
    assert row.startswith(str(root / name)), row
    return list(map(int, row.rsplit(maxsplit=5)[1:]))


with tempfile.TemporaryDirectory() as folder:
    root = Path(folder)
    encode(
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55",
        "a.wav",
    )
    reference = check("a.wav")
    assert reference[:3] == [44100, 24255, 0]
    for ext, codec in [
        ("au", "pcm_s16be"),
        ("aiff", "pcm_s16be"),
        ("flac", "flac"),
        ("oga", "flac"),
        ("mp4", "flac"),
        ("mka", "flac"),
        ("mov", "pcm_s16le"),
        ("mkv", "pcm_s16le"),
    ]:
        name = "a." + ext
        encode("-i", "a.wav", "-c:a", codec, "-strict", "-2", name)
        assert check(name) == reference, name
    encoded = bytearray((root / "a.flac").read_bytes())
    encoded[-1] ^= 1
    (root / "bad.flac").write_bytes(encoded)
    # What is in front of a damaged end still plays, but not the damage.
    assert check("bad.flac")[:3] == [44100, 24255 // 4608 * 4608, 0]
    encode("-f", "lavfi", "-i", "testsrc2=s=160x120:d=0.5", "test.y4m")
    assert check("test.y4m")[2] == 13
    for codec in ["rawvideo", "mjpeg"]:
        name = codec + ".avi"
        encode(
            "-i",
            "test.y4m",
            "-i",
            "a.wav",
            "-c:v",
            codec,
            "-threads",
            "1",
            "-c:a",
            "pcm_s16le",
            name,
        )
        result = check(name)
        assert result[2] == 13 and result[3] == reference[3] and result[4] != 0
    for ext in ["mov", "mp4", "mkv"]:
        name = "mj." + ext
        encode(
            "-i",
            "mjpeg.avi",
            "-c:v",
            "copy",
            "-c:a",
            "copy" if ext == "mov" else "flac",
            "-strict",
            "-2",
            name,
        )
        assert check(name) == result, name
    print("15 synthetic playback fixtures and corrupt FLAC rejection passed")
