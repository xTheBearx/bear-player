"""Synthetic codec regression vectors. FFmpeg is an independent test oracle only."""
import array
import math
import os
import subprocess as sp
import tempfile
from pathlib import Path


def ff(*args):
    return sp.check_output(["ffmpeg", "-nostdin", "-loglevel", "error", *args], cwd=root)


def example(name, *files):
    exe = Path("target/release/examples") / (name + (".exe" if os.name == "nt" else ""))
    return sp.check_output([exe, *(root / path for path in files)])


def compare_audio(name, delay=0):
    actual = array.array("f", example("pcm", name))[delay * 2:]
    expected = array.array("f", ff("-i", name, "-f", "f32le", "-"))
    assert len(actual) >= len(expected) - 2048, name
    n = min(len(actual), len(expected))
    assert n > 8000 and max(actual) > 0.1
    rms = math.sqrt(sum((a-b)**2 for a, b in zip(actual, expected)) / n)
    print(name, "RMS error", rms)
    assert rms < 0.0001, (name, rms)


def compare_video(name):
    raw = ff("-i", name, "-vsync", "0", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-")
    assert len(raw) == 13 * 28800, name
    # Apply the player's documented limited-range BT.601 rounding to
    # the reference decoder's YUV, isolating errors in the AVC decoder.
    expected = bytearray()
    for pos in range(0, len(raw), 28800):
        for i in range(19200):
            y = 298 * (raw[pos+i] - 16)
            j = pos + 19200 + (i//320)*80 + i%160//2
            u, v = raw[j]-128, raw[j+4800]-128
            for c in (y+409*v, y-100*u-208*v, y+516*u):
                expected.append(max(0, min(255, (c+128) >> 8)))
    actual = example("rgb", name)
    assert actual == expected, (name, sum(a != b for a, b in zip(actual, expected)))
    print(name, "13 matching RGB frames")


sp.run(["cargo", "build", "--release", "--locked", "--examples"], check=True)
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    ff("-f", "lavfi", "-i", "aevalsrc=0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55", "signal.wav")
    ff("-f", "lavfi", "-i", "testsrc2=s=160x120:d=0.5", "video.y4m")
    for ext in ["flac", "au"]:
        ff("-i", "signal.wav", "signal." + ext)
    for rate in ["32000", "44100", "48000"]:
        ff("-i", "signal.wav", "-ar", rate, "-b:a", "128k", rate+".mp3")
        compare_audio(rate+".mp3", 2257)  # Xing packet + encoder and synthesis delay
    ff("-i", "signal.wav", "-aac_pns", "0", "lc.aac")
    compare_audio("lc.aac")
    ff("-i", "signal.wav", "noise.aac")
    avc = ["-c:v", "libx264", "-profile:v", "baseline", "-preset", "ultrafast", "-threads:v", "1"]
    ff("-i", "video.y4m", *avc, "-x264-params", "keyint=1:deblock=0,0", "intra.h264")
    ff("-i", "video.y4m", "-i", "signal.wav", *avc, "-c:a", "aac", "-aac_pns", "0", "movie.mp4")
    ff("-i", "movie.mp4", "-c", "copy", "movie.mkv")
    ff("-i", "video.y4m", "-c:v", "libx264", "-profile:v", "baseline", "-threads:v", "1", "multi.h264")
    ff("-stream_loop", "14", "-i", "signal.wav", "-q:a", "3", "long.mp3")
    # Place moov after a sparse 1 GiB free box. Media offsets are unchanged.
    src = (root / "movie.mp4").read_bytes()
    pos = src.rindex(b"moov") - 4
    assert pos > src.index(b"mdat")
    with (root / "sparse.mp4").open("wb") as f:
        f.write(src[:pos])
        f.write((1 << 30).to_bytes(4, "big") + b"free")
        f.seek(pos + (1 << 30))
        f.write(src[pos:])
    compare_audio("movie.mp4")
    for path in ["intra.h264", "multi.h264", "movie.mp4", "movie.mkv"]:
        compare_video(path)
    print(example("seek", "signal.wav", "signal.au", "signal.flac", "video.y4m",
                  "32000.mp3", "44100.mp3", "48000.mp3", "lc.aac", "noise.aac",
                  "movie.mp4", "movie.mkv", "long.mp3", "multi.h264", "sparse.mp4").decode())
    ff("-i", "video.y4m", "-c:v", "libx264", "-profile:v", "high", "high.h264")
    assert b"Unsupported" in example("check", "high.h264")
