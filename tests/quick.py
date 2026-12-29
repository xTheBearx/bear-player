#!/usr/bin/env python3
"""Films that start before all of the file is known must show the same pictures
and play the same sound as after a complete reading, from any place and
whenever the rest becomes known. Needs ffmpeg. Takes about two minutes."""
import concurrent.futures as cf, os, pathlib, re, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILM = "-f lavfi -i testsrc2=s=320x180:r=24000/1001:d=60"
# A rising tone, so that a wrong place is heard.
TONE = "-f lavfi -i aevalsrc=0.4*sin(2*PI*(30+0.5*t)*t):d=60:s=48000"
TEXT = "1\n00:00:01,000 --> 00:00:03,000\nOne\n\n2\n00:00:50,000 --> 00:00:52,000\nTwo\n"
X264 = "-c:v libx264 -preset veryfast -pix_fmt yuv420p -bf 3"
VPX = "-deadline realtime -cpu-used 8"
JOBS = {
    "avc.mkv": f"{FILM} {TONE} -i TEXT {X264} -g 100 -c:a aac -c:s srt",
    "hevc.mkv": f"{FILM} {TONE} -c:v libx265 -preset ultrafast -x265-params log-level=0:bframes=4:keyint=120:open-gop=1 -c:a ac3",
    "vp9.webm": f"{FILM} {TONE} -c:v libvpx-vp9 {VPX} -g 120 -c:a libopus",
    "vp8.webm": f"{FILM} {TONE} -c:v libvpx {VPX} -g 90 -c:a libvorbis",
    "silent.mkv": f"{FILM} {X264} -x264-params open-gop=1:keyint=80",
    "long-groups.mkv": f"{FILM} {TONE} {X264} -g 1500 -c:a flac -cluster_time_limit 1000",
    # Sound after the first seconds is found by a complete reading only.
    "late-sound.mkv": f"{FILM} -itsoffset 20 {TONE} {X264} -c:a aac",
    "uneven.mkv": f"{FILM} {TONE} -vf select='not(mod(n\\,7))+lt(mod(n\\,50)\\,20)' -fps_mode vfr {X264} -g 60 -c:a libmp3lame",
}


def main():
    build = ["cargo", "test", "--release", "--locked", "--lib", "--no-run"]
    out = subprocess.run(build, cwd=ROOT, capture_output=True, text=True, check=True).stderr
    program = str(ROOT / re.findall(r"\(([^()]*bear_player-[^()]*)\)", out)[0])
    with tempfile.TemporaryDirectory() as folder:
        text = pathlib.Path(folder, "text.srt")
        text.write_text(TEXT)

        def check(name):
            path = pathlib.Path(folder, name)
            command = JOBS[name].replace("'", "").replace("TEXT", str(text)).split()
            subprocess.run(["ffmpeg", "-v", "error", "-y", *command, path], check=True)
            late = {"BEAR_LATE": "1"} if name.startswith("late") else {}
            run = subprocess.run([program, "parts_equal_the_whole", "--ignored", "--nocapture"],
                                 env=dict(os.environ, BEAR_FILM=str(path), **late), capture_output=True, text=True)
            found = re.search(r".*panicked.*\n.*", run.stdout + run.stderr)
            good = run.returncode == 0 and " 1 passed" in run.stdout
            return name, good, found.group(0) if found else ""

        bad = 0
        with cf.ThreadPoolExecutor(3) as pool:
            for name, good, text in pool.map(check, sys.argv[1:] or list(JOBS)):
                bad += not good
                print("ok  " if good else "FAIL", f"{name:16}", text, flush=True)
    sys.exit(bool(bad))


main()
