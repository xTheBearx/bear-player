#!/usr/bin/env python3
"""Films that start before all of the file is known must show the same pictures
and play the same sound as after a complete reading, from any place and
whenever the rest becomes known. The last films are played by the restricted
process of the desktop. Needs ffmpeg. Takes about three minutes."""
import concurrent.futures as cf
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILM = "-f lavfi -i testsrc2=s=320x180:r=24000/1001:d=60"
# A rising tone, so that a wrong place is heard.
TONE = "-f lavfi -i aevalsrc=0.4*sin(2*PI*(30+0.5*t)*t):d=60:s=48000"
TEXT = (
    "1\n00:00:01,000 --> 00:00:03,000\nOne\n\n"
    "2\n00:00:50,000 --> 00:00:52,000\nTwo\n"
)
X264 = "-c:v libx264 -preset veryfast -pix_fmt yuv420p -bf 3"
VPX = "-deadline realtime -cpu-used 8"
JOBS = {
    "avc.mkv": f"{FILM} {TONE} -i TEXT {X264} -g 100 -c:a aac -c:s srt",
    "hevc.mkv": (
        f"{FILM} {TONE} -c:v libx265 -preset ultrafast -x265-params "
        "log-level=0:bframes=4:keyint=120:open-gop=1 -c:a ac3"
    ),
    "vp9.webm": f"{FILM} {TONE} -c:v libvpx-vp9 {VPX} -g 120 -c:a libopus",
    "vp8.webm": f"{FILM} {TONE} -c:v libvpx {VPX} -g 90 -c:a libvorbis",
    "silent.mkv": f"{FILM} {X264} -x264-params open-gop=1:keyint=80",
    "long-groups.mkv": (
        f"{FILM} {TONE} {X264} -g 1500 "
        "-c:a flac -cluster_time_limit 1000"
    ),
    # Sound after the first seconds is found by a complete reading only.
    "late-sound.mkv": f"{FILM} -itsoffset 20 {TONE} {X264} -c:a aac",
    "avc.ts": (
        f"{FILM} {TONE} {X264} "
        "-x264-params open-gop=1:keyint=80 -c:a aac"
    ),
    "hevc.m2ts": (
        f"{FILM} {TONE} -c:v libx265 -preset ultrafast "
        "-x265-params log-level=0:keyint=120 -c:a ac3"
    ),
    # The time stamps pass their limit after some seconds.
    "wrap.ts": (
        f"{FILM} {TONE} -c:v mpeg2video -b:v 2M -bf "
        "2 -g 15 -c:a mp2 -output_ts_offset 95420"
    ),
    # The same again behind it, so that the time stamps start anew.
    "joined.ts": f"{FILM} {TONE} {X264} -g 50 -c:a aac",
    "dvd.vob": (
        f"{FILM} {TONE} -c:v mpeg2video -b:v 3M "
        "-bf 2 -g 15 -c:a ac3 -f vob"
    ),
    "old.mpg": f"{FILM} {TONE} -c:v mpeg1video -b:v 2M -bf 2 -g 12 -c:a mp2",
    "avc.flv": f"{FILM} {TONE} {X264} -g 100 -c:a aac",
    "sorenson.flv": (
        f"{FILM} {TONE} -c:v flv1 -q:v 5 -g 60 "
        "-c:a libmp3lame -ar 44100"
    ),
    "theora.ogv": f"{FILM} {TONE} -c:v libtheora -q:v 5 -g 64 -c:a libvorbis",
    "vp8.ogv": f"{FILM} {TONE} -c:v libvpx {VPX} -g 90 -c:a libopus",
    "xvid.avi": (
        f"{FILM} {TONE} -c:v mpeg4 -vtag XVID "
        "-bf 2 -q:v 4 -g 100 -c:a libmp3lame"
    ),
    "avc.avi": f"{FILM} {TONE} {X264} -g 100 -c:a ac3",
    "camera.avi": (
        f"{FILM} {TONE} -c:v mjpeg -q:v 5 "
        "-pix_fmt yuvj420p -c:a pcm_s16le"
    ),
    "mpeg4.mkv": f"{FILM} {TONE} -c:v mpeg4 -bf 2 -q:v 4 -g 100 -c:a ac3",
    "wmv2.wmv": f"{FILM} {TONE} -c:v wmv2 -q:v 4 -g 100 -c:a wmav2 -b:a 192k",
    "wmv1.wmv": f"{FILM} {TONE} -c:v wmv1 -q:v 5 -g 60 -c:a wmav1 -b:a 192k",
    "mp3.asf": f"{FILM} {TONE} -c:v wmv2 -q:v 5 -g 80 -c:a libmp3lame",
    "pcm.wmv": f"{FILM} {TONE} -c:v wmv2 -q:v 5 -g 80 -c:a pcm_s16le",
    "silent.wmv": f"{FILM} -c:v wmv2 -q:v 5 -g 80",
    "uneven.mkv": (
        f"{FILM} {TONE} -vf select='not(mod(n\\,7))+lt(mod(n\\,50)\\,20)' "
        f"-fps_mode vfr {X264} -g 60 -c:a libmp3lame"
    ),
}

# These have to be known completely for a jump.
WAITS = ["joined.ts", "wmv1.wmv"]
# Only films of 16 MB and more start by a part there.
ISOLATED = {
    "isolated.mkv": (
        f"{FILM} {TONE} {X264} -b:v 5M -minrate 5M -maxrate "
        "5M -bufsize 5M -nal-hrd cbr -g 100 -c:a flac"
    ),
    "isolated.ts": f"{FILM} {TONE} {X264} -g 100 -c:a aac -muxrate 4M",
    "isolated.wmv": (
        f"{FILM} {TONE} -c:v wmv2 -b:v 5M "
        "-minrate 5M -g 100 -c:a pcm_s16le"
    ),
}
JOBS.update(ISOLATED)


def tests(kind):
    build = ["cargo", "test", "--release", "--locked", *kind, "--no-run"]
    out = subprocess.run(
        build, cwd=ROOT, capture_output=True, text=True, check=True
    ).stderr
    return str(ROOT / re.findall(r"\(([^()]*bear_player-[^()]*)\)", out)[0])


def _programs():
    program = tests(["--lib"])
    desktop = tests(["--bin", "bear-player"])
    build = [
        "cargo",
        "build",
        "--release",
        "--locked",
        "--bin",
        "bear-player",
        "--message-format=json",
    ]
    out = subprocess.run(
        build, cwd=ROOT, capture_output=True, text=True, check=True
    ).stdout
    player = [
        m["executable"]
        for m in map(json.loads, out.splitlines())
        if m.get("executable")
    ][-1]
    return program, desktop, player


def _check(name, folder, subtitles, programs):
    return compare_case((name, JOBS[name]), folder, subtitles, programs)


def compare_case(case, folder, subtitles, programs):
    name, options = case
    program, desktop, player = programs
    path = pathlib.Path(folder, name)
    command = options.replace("'", "").replace("TEXT", str(subtitles)).split()
    subprocess.run(
        ["ffmpeg", "-v", "error", "-y", *command, path], check=True
    )
    if name.startswith("joined"):
        path.write_bytes(path.read_bytes() * 2)
    late = {"BEAR_LATE": "1"} if name.startswith("late") else {}
    if name in WAITS:
        late = {"BEAR_WAITS": "1"}
    test = [program, "parts_equal_the_whole"]
    if name in ISOLATED:
        test = [desktop, "worker_starts_by_a_part"]
        late = {"BEAR_TEST_WORKER": player}
    run = subprocess.run(
        [*test, "--ignored", "--nocapture"],
        env=dict(os.environ, BEAR_FILM=str(path), **late),
        capture_output=True,
        text=True,
    )
    if "LLVM Profile Error:" in run.stderr:
        return name, False, run.stderr.strip()
    found = re.search(r".*panicked.*\n.*", run.stdout + run.stderr)
    good = run.returncode == 0 and " 1 passed" in run.stdout
    return name, good, found.group(0) if found else ""


def main():
    programs = _programs()
    with tempfile.TemporaryDirectory() as folder:
        subtitles = pathlib.Path(folder, "text.srt")
        subtitles.write_text(TEXT)

        def check(name):
            return _check(name, folder, subtitles, programs)

        bad = 0
        with cf.ThreadPoolExecutor(3) as pool:
            for name, good, text in pool.map(check, sys.argv[1:] or list(JOBS)):
                bad += not good
                print(
                    "ok  " if good else "FAIL", f"{name:16}", text, flush=True
                )
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
