"""Compare flash and pulse timing in the indexed player and test oracle."""

from dataclasses import dataclass
from pathlib import Path
import array
import json
import math
import subprocess
import tempfile
import wave


@dataclass(frozen=True)
class SyncRun:
    root: Path
    program: Path


def check(root, program=Path("target/release/examples/sync")):
    run = SyncRun(root, program)
    fixtures(run, [5, 15, 25], False)
    # Align the video flashes with 32 ms E-AC-3 packet boundaries.
    fixtures(run, [4, 12, 20], True)


def _pulse_sources(run, marks):
    root = run.root
    samples = array.array("h", [0]) * (48000 * 6 // 5)
    for index in marks:
        for n in range(480):
            samples[index * 1920 + n] = round(
                24000 * math.sin(2 * math.pi * n / 48)
            )
    with wave.open(str(root / "clicks.wav"), "wb") as w:
        w.setparams((1, 2, 48000, 0, "NONE", ""))
        w.writeframes(samples.tobytes())
    with (root / "flash.y4m").open("wb") as v:
        v.write(b"YUV4MPEG2 W160 H120 F25:1 Ip A1:1 C420\n")
        for i in range(30):
            v.write(
                b"FRAME\n"
                + bytes([235 if i in marks else 16]) * 19200
                + b"\x80" * 9600
            )
    return root


def fixtures(run, marks, hybrid):
    root = _pulse_sources(run, marks)
    cases = ENCODINGS
    if hybrid:
        from hybrid import packet

        quiet = packet(15, 0, (11, 10, 10), silent=True)
        burst = packet(15, 3, (11, 10, 10))
        (root / "bursts.eac3").write_bytes(
            b"".join(burst if i in (5, 15, 25) else quiet for i in range(38))
        )
        cases = [("aht.mkv", "libx264", "copy", ["-bf", "0"])]
    for case in cases:
        compare(run, marks, hybrid, case)


ENCODINGS = [
    ("avc.mp4", "libx264", "aac", ["-bf", "0", "-aac_pns", "0"]),
    (
        "hevc.mp4",
        "libx265",
        "aac",
        [
            "-x265-params",
            "log-level=error:pools=none:wpp=0:open-gop=0",
            "-aac_pns",
            "0",
        ],
    ),
    ("vp8.webm", "libvpx", "libvorbis", []),
    ("vp9.webm", "libvpx-vp9", "libvorbis", []),
    (
        "av1.webm",
        "libaom-av1",
        "libopus",
        [
            "-crf",
            "0",
            "-g",
            "1",
            "-cpu-used",
            "6",
            "-application",
            "lowdelay",
            "-frame_duration",
            "5",
        ],
    ),
    (
        "av1.mp4",
        "libaom-av1",
        "aac",
        ["-crf", "0", "-g", "1", "-cpu-used", "6", "-aac_pns", "0"],
    ),
    (
        "av1inter.webm",
        "libaom-av1",
        "libopus",
        [
            "-crf",
            "32",
            "-cpu-used",
            "6",
            "-application",
            "lowdelay",
            "-frame_duration",
            "5",
        ],
    ),
    (
        "av1inter.mp4",
        "libaom-av1",
        "aac",
        ["-crf", "32", "-cpu-used", "6", "-aac_pns", "0"],
    ),
    ("wmv1.asf", "wmv1", "wmav1", []),
    ("wmv2.asf", "wmv2", "wmav2", []),
    (
        "opus.webm",
        "libvpx",
        "libopus",
        ["-ar", "16000", "-application", "voip"],
    ),
    ("hybrid.webm", "libvpx", "libopus", ["-application", "voip"]),
    (
        "celt.webm",
        "libvpx-vp9",
        "libopus",
        ["-application", "lowdelay", "-frame_duration", "5"],
    ),
    (
        "surround.webm",
        "libvpx",
        "libopus",
        ["-mapping_family", "1", "-af", "pan=5.1|FL=c0|FR=c0"],
    ),
    ("late.mkv", "libx264", "ac3", ["-bf", "0"]),
    ("early.mkv", "libx264", "ac3", ["-bf", "0"]),
    ("ac3.mkv", "libx264", "ac3", ["-bf", "0"]),
    ("eac3.mkv", "libx264", "eac3", ["-bf", "0"]),
    ("mpeg1.mpg", "mpeg1video", "mp2", ["-bf", "0"]),
    ("mpeg2.ts", "mpeg2video", "mp2", ["-bf", "0"]),
]


def _audio_layout(name, hybrid):
    bitrate, channels = {
        "opus.webm": ("12k", 1),
        "hybrid.webm": ("20k", 1),
        "celt.webm": ("96k", 2),
        "surround.webm": ("320k", 6),
    }.get(name, ("128k", 2))
    intentional = {"late.mkv": 60, "early.mkv": -60}.get(name, 0)
    if hybrid:
        channels = 1
        # The synthesized burst first crosses the threshold at sample 202.
        intentional = 202 / 48
        sound = ["-f", "eac3", "-i", "bursts.eac3"]
        layout = []
    else:
        sound = ["-itsoffset", str(intentional / 1000), "-i", "clicks.wav"]
        layout = ["-b:a", bitrate, "-ac", str(channels)]
    return channels, sound, layout, intentional


def compare(run, marks, hybrid, case):
    name, video, audio, flags = case
    path = run.root / name

    def ff(*args):
        command = ["ffmpeg", "-y", "-loglevel", "error", *args]
        return subprocess.check_output(command, cwd=run.root)

    channels, sound, layout, intentional = _audio_layout(name, hybrid)
    ff(
        "-i",
        "flash.y4m",
        *sound,
        "-threads",
        "1",
        "-c:v",
        video,
        "-c:a",
        audio,
        *layout,
        *flags,
        name,
    )
    verify(ff, (name, path, run.program), marks, (channels, intentional))


def _measured_times(program, path):
    output = subprocess.check_output([program, path], text=True)

    def times(tag):
        return [
            float(s.split()[1])
            for s in output.splitlines()
            if s.startswith(tag)
        ]

    vid, aud = times("video"), times("audio")
    return vid, aud


def _timestamp_skew(path):
    probe = json.loads(
        subprocess.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "frame=media_type,best_effort_timestamp_time",
                "-of",
                "json",
                path,
            ]
        )
    )["frames"]

    def origin(kind):
        return next(
            float(f["best_effort_timestamp_time"])
            for f in probe
            if f["media_type"] == kind and "best_effort_timestamp_time" in f
        )

    skew = origin("audio") - origin("video")
    return skew


def _reference_pulses(pcm, marks):
    ref = [
        next(
            j
            for j in range(i * 1920 - 3000, i * 1920 + 3000)
            if abs(pcm[j]) > 0.25
        )
        / 48000
        for i in marks
    ]
    return ref


def _video_offsets(name, vid, marks, skew):
    # Sound in front of the first picture moves the pictures. FFmpeg also
    # counts 256 priming samples if they come before the start.
    starts = [v - i / 25 for v, i in zip(vid, marks)]
    assert max(starts) - min(starts) < 0.001
    assert (
        min(abs(starts[0] - v) for v in (0, max(0, -skew - 256 / 48000)))
        < 0.001
    ), (
        name,
        starts,
        skew,
    )
    return starts


def verify(ff, source, marks, audio):
    channels, intentional = audio
    name, path, program = source
    vid, aud = _measured_times(program, path)
    rgb = ff(
        "-i", name, "-vsync", "0", "-pix_fmt", "gray", "-f", "rawvideo", "-"
    )
    assert [i for i, v in enumerate(rgb[::19200]) if v > 128] == marks
    pcm = array.array("f", ff("-i", name, "-ar", "48000", "-f", "f32le", "-"))[
        ::channels
    ]
    skew = _timestamp_skew(path)
    ref = _reference_pulses(pcm, marks)
    assert len(aud) == len(vid) == 3, (name, aud, vid)
    errors = [round((a - v) * 1000, 3) for a, v in zip(aud, vid)]
    starts = _video_offsets(name, vid, marks, skew)
    delta = max(abs(a - starts[0] - b - skew) for a, b in zip(aud, ref))
    print(
        name,
        errors,
        "ms, max reference difference",
        round(delta * 1000, 3),
        "ms",
        flush=True,
    )
    assert delta < 0.001, (name, ref, aud, skew)
    assert max(abs(e - intentional) for e in errors) < 1
    assert max(errors) - min(errors) < 1


if __name__ == "__main__":
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--example", "sync"],
        check=True,
    )
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp))
