"""Compatibility survey for every claimed codec.

Files are written the way common tools write them (default encoder settings and
the variations found in the wild), then played from start to end and compared
with FFmpeg. FFmpeg is only an encoder and an independent reference here.

    python tests/compat.py              run every case
    python tests/compat.py h264 aac     run the cases whose name contains a word
    python tests/compat.py stream.vob   compare files which already exist
    python tests/compat.py --json FILE  also write the results to a file
    python tests/compat.py --program PATH  run a prebuilt survey binary
"""
import argparse
import json
import os
import subprocess as sp
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from codec_cases import survey_audio, survey_images, survey_legacy, survey_video
from codec_cases.survey_options import case

CASES = [
    *survey_video.CASES,
    *survey_legacy.CASES,
    *survey_audio.CASES,
    *survey_images.CASES,
]

SURVEY = "survey.exe" if os.name == "nt" else "survey"
EXE = (Path("target/release/examples") / SURVEY).resolve()
# Motion, a scene change and noise exercise prediction and intra refresh.
VIDEO = (
    "testsrc2=s={s}:r={r}:d={d}[a];"
    "mandelbrot=s={s}:r={r}:end_pts=200,trim=duration={d}[b];"
    "[a][b]overlay=x='if(lt(t,{h}),-w/3+80*t,0)':shortest=1,"
    "noise=alls=6:allf=t"
)
SOUND = (
    "aevalsrc='0.35*sin(2*PI*440*t)+0.12*sin(2*PI*3300*t)*lt(mod(t,0.5),0.1)"
    "|0.3*sin(2*PI*660*t)':s={rate}:d={d}"
)


def run(args, *, timeout=400):
    return sp.run(args, check=False, capture_output=True, timeout=timeout)


def audio_source(c):
    if not c["ch"]:
        return SOUND.format(rate=c["rate"], d=c["d"])
    layout = c["ch"].split("(")[0]
    channels = {"quad": 4, "5.0": 5, "5.1": 6, "7.1": 8}[layout]
    tones = "|".join(
        f"0.2*sin(2*PI*{300 + 170 * i}*t)" for i in range(channels)
    )
    return f"aevalsrc='{tones}':c={c['ch']}:s={c['rate']}:d={c['d']}"


def generate(c, path):
    cmd = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y"]
    n = 0
    if c["v"]:
        video = VIDEO.format(s=c["s"], r=c["r"], d=c["d"], h=c["d"] / 2)
        cmd += ["-f", "lavfi", "-i", video]
        n = 1
    if c["a"]:
        src = audio_source(c)
        cmd += ["-f", "lavfi", "-i", src]
    if c["v"]:
        cmd += ["-map", "0:v", *c["v"]]
    if c["a"]:
        cmd += ["-map", f"{n}:a", *c["a"]]
    cmd += ["-threads", "2", *c["args"], str(path)]
    p = run(cmd)
    if p.returncode:
        return p.stderr.decode(errors="replace").strip()[-300:]
    return None


def reference(path, info, tmp, matrix="auto"):
    """Decode with FFmpeg into the player's output format."""
    out = {}
    if info.get("w"):
        probe = run([
            "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
            "stream=codec_name,pix_fmt,color_range,color_space,width,height",
            "-of", "json", str(path),
        ])
        q = json.loads(probe.stdout)
        s = (q.get("streams") or [{}])[0]
        out["pix"] = s.get("pix_fmt", "")
        filters = (
            "scale=flags=neighbor+accurate_rnd+full_chroma_int:in_color_matrix="
            + matrix + ",format=rgb24"
        )
        # Several threads give FFmpeg wrong B pictures of interlaced MPEG-4.
        alone = ["-threads", "1"] if s.get("codec_name") == "mpeg4" else []
        p = run([
            "ffmpeg", "-nostdin", "-v", "error", *alone, "-i", str(path),
            "-map", "0:v:0", "-fps_mode", "passthrough",
            "-vf", filters, "-f", "rawvideo", str(tmp),
        ])
        out["video_error"] = p.stderr.decode(errors="replace")[-200:]
    return out


def compare_video(path, result, outputs, tolerance):
    ref, rgb = outputs
    if not result["w"]:
        return ["no picture"]
    problems = []
    # DV of high definition has no mark of its colours, which SMPTE ST 370 sets.
    reference(path, result, ref, "bt709" if tolerance == "709" else "auto")
    size = result["w"] * result["h"] * 3
    a = np.fromfile(rgb, np.uint8)
    b = np.fromfile(ref, np.uint8)
    na, nb = a.size // size, b.size // size
    if na != nb or b.size % size:
        problems.append(f"{na} frames, reference has {b.size / size:g}")
    worst = 99.0
    for i in range(min(na, nb)):
        frame = slice(i * size, (i + 1) * size)
        e = a[frame].astype(np.int32) - b[frame]
        mse = float(np.mean(e * e))
        psnr = 99.0 if mse == 0 else 10 * np.log10(65025 / mse)
        if psnr < worst:
            worst, result["worst_frame"] = psnr, i
    result["psnr"] = round(worst, 1)
    if tolerance != "skip-color" and worst < 38:
        index = result["worst_frame"]
        problems.append(f"picture differs from frame {index} ({worst:.1f} dB)")
    return problems


def compare_audio(path, result, pcm):
    if not result["samples"]:
        return ["no sound"]
    problems = []
    # The player scales a downmix so that it cannot clip, which is also
    # FFmpeg's behaviour for integer output but not for float output.
    layout = ["-af", "aresample=rematrix_maxval=1", "-ac", "2"]
    p = run([
        "ffmpeg", "-nostdin", "-v", "error", "-i", str(path),
        "-map", "0:a:0", *layout, "-ar", str(result["rate"]),
        "-f", "f32le", "-",
    ])
    b = np.frombuffer(p.stdout, np.float32).reshape(-1, 2)
    a = np.fromfile(pcm, np.float32).reshape(-1, 2)
    corr, lag, gain = align(a, b)
    result.update(corr=round(corr, 4), lag=lag, gain=round(gain, 3))
    if corr < 0.985:
        problems.append(f"sound differs (correlation {corr:.3f})")
    if abs(len(a) - len(b)) > result["rate"] * 0.12:
        problems.append(f"{len(a)} samples, reference has {len(b)}")
    return problems


def assess(c, path, result, outputs):
    ref, rgb, pcm = outputs
    if result["error"]:
        return [result["error"]]
    problems = []
    if c["v"]:
        problems.extend(compare_video(path, result, (ref, rgb), c["tol"]))
    if c["a"]:
        problems.extend(compare_audio(path, result, pcm))
    return problems


def _compare(c, folder, program):
    result = {"name": c["name"], "ok": False}
    path = c.get("path")
    if not path:
        path = folder / c["name"]
        error = generate(c, path)
        if error:
            return dict(result, skipped="encoder: " + error)
    # Files from different folders may share a name.
    stem = f"{abs(hash(str(path)))}-{path.name}"
    rgb, pcm, ref = (folder / (stem + ext) for ext in (".rgb", ".f32", ".ref"))
    p = run([str(program), str(path), str(rgb), str(pcm)])
    if p.returncode or not p.stdout:
        message = p.stderr.decode(errors="replace")[-300:]
        return dict(result, error="crashed: " + message)
    if b"LLVM Profile Error:" in p.stderr:
        return dict(result, error=p.stderr.decode(errors="replace")[-300:])
    result.update(json.loads(p.stdout))
    problems = assess(c, path, result, (ref, rgb, pcm))
    for f in (rgb, pcm, ref):
        f.unlink(missing_ok=True)
    result["ok"] = not problems
    if problems:
        result["error"] = "; ".join(problems)
    return result


def compare(c, folder, program=EXE):
    try:
        result = _compare(c, folder, program)
    except sp.TimeoutExpired as error:
        tool = Path(error.cmd[0]).name
        result = {
            "name": c["name"],
            "ok": False,
            "error": f"{tool} timed out after {error.timeout} s",
        }
    if os.getenv("BEAR_SURVEY_PROGRESS"):
        state = "ok" if result["ok"] else "failed"
        print(f"{state}: {c['name']}", file=sys.stderr, flush=True)
    return result


def kinds(path):
    """Which streams of an existing file have to be compared."""
    p = run([
        "ffprobe", "-v", "error", "-show_entries",
        "stream=codec_type", "-of", "csv=p=0", str(path),
    ])
    found = p.stdout.decode()
    return {"v": "video" in found, "a": "audio" in found}


def offset(a, b):
    """Find the most correlated alignment within 4096 samples."""
    if min(len(a), len(b)) < 8192:
        a, b = (np.pad(v, ((0, max(0, 8192 - len(v))), (0, 0))) for v in (a, b))
    n = min(len(a), len(b), 1 << 17)
    x, y = a[:n], b[:n]
    size = 2 * n
    cross = sum(
        np.fft.irfft(
            np.fft.rfft(x[:, i], size) * np.conj(np.fft.rfft(y[:, i], size)),
            size,
        )
        for i in (0, 1)
    )
    lags = np.concatenate([cross[:4097], cross[-4096:]])
    k = int(np.argmax(lags))
    lag = k if k <= 4096 else k - 8193
    return x, y, lag


def align(a, b):
    """Return correlation, lag and gain after aligning the stereo channels."""
    if not len(a) or not len(b):
        return 0.0, 0, 0.0
    if not a.any() and not b.any():
        return 1.0, 0, 1.0
    x, y, lag = offset(a, b)
    if lag > 0:
        x, y = x[lag:], y[:len(y) - lag]
    elif lag < 0:
        x, y = x[:len(x) + lag], y[-lag:]
    den = float(np.sqrt(np.sum(x * x) * np.sum(y * y))) or 1.0
    gain = float(np.sqrt(np.sum(x * x) / (np.sum(y * y) or 1)))
    return float(np.sum(x * y) / den), lag, gain


REFERENCE = Path(__file__).resolve().parents[1] / "data/baselines/compat.json"


def print_case(row):
    state = "skip" if row.get("skipped") else "ok  " if row["ok"] else "FAIL"
    note = row.get("skipped") or row.get("error") or ""
    metrics = ("psnr", "corr", "lag", "gain")
    quality = " ".join(f"{k}={row[k]}" for k in metrics if k in row)
    print(f"{state} {row['name']:28} {quality}  {note}")


def print_results(results, expected=None):
    for row in results:
        print_case(row)
    failed = not results or any(
        not r["ok"] or r.get("skipped") for r in results
    )
    if expected is not None:
        missing = Counter(expected) - Counter(r["name"] for r in results)
        for name, count in missing.items():
            print(f"FAIL missing reference case {name} ({count})")
        failed = failed or bool(missing)
    print(f"\n{sum(r['ok'] for r in results)} of {len(results)} play correctly")
    return bool(failed)


def select_cases(args):
    if not args:
        return CASES, json.loads(REFERENCE.read_text())
    files = [Path(a) for a in args if Path(a).is_file()]
    words = [a for a in args if not Path(a).is_file()]
    cases = [c for c in CASES if any(w in c["name"] for w in words)]
    for f in files:
        file_case = case(f.name, tol="idct") | kinds(f)
        cases.append(dict(file_case, path=f.resolve()))
    return cases, None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--program", type=Path)
    parser.add_argument("cases", nargs="*")
    args = parser.parse_intermixed_args()
    if args.program:
        program = args.program.resolve(strict=True)
    else:
        sp.run([
            "cargo", "build", "--release", "--locked", "--quiet",
            "--example", "survey",
        ], check=True)
        program = EXE
    cases, expected = select_cases(args.cases)
    jobs = int(os.environ.get("JOBS") or os.cpu_count())
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        with ThreadPoolExecutor(jobs) as pool:
            rows = pool.map(lambda c: compare(c, folder, program), cases)
            results = list(rows)
    failed = print_results(results, expected)
    if args.json:
        args.json.write_text(json.dumps(results, indent=1))
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
