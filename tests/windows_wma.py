"""Generate or capture Windows Media fixtures on Windows. Replay on Windows or Linux."""

import argparse
import array
import hashlib
import json
import math
import os
from pathlib import Path
import random
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CASES = {
    # Media tag, rate, channels, VBR, ordinal within matching formats.
    "voice8": (10, 8000, 1, 0, 0),
    "voice16": (10, 16000, 1, 0, 0),
    "pro": (0x162, 44100, 2, 0, 0),
    "pro-vbr": (0x162, 48000, 2, 1, 0),
    "lossless": (0x163, 44100, 2, 1, 0),
    "lossless48": (0x163, 48000, 2, 1, 0),
    "legacy": (0x160, 44100, 2, 0, 0),
}

# Keep the original default fixture set compatible with earlier runs.
DEFAULT_CASES = tuple(CASES)
CASES.update(
    {
        "legacy16": (0x160, 16000, 1, 0, 0),
        "legacy22": (0x160, 22050, 1, 0, 0),
        "legacy48": (0x160, 48000, 2, 0, 0),
        "pro32": (0x162, 32000, 2, 0, 0),
        "pro48": (0x162, 48000, 2, 0, 0),
        "pro51": (0x162, 44100, 6, 0, 0),
        "pro71": (0x162, 48000, 8, 0, 0),
        "pro44-vbr": (0x162, 44100, 2, 1, 0),
    }
)
for rate in (8, 16):
    for mode in ("speech", "music", "mixed"):
        CASES[f"voice{rate}-{mode}"] = (*CASES[f"voice{rate}"], mode)


def surround_source(rate, channels):
    """End a short multitone test abruptly to exercise the encoder's final frame."""
    rng = random.Random(719)
    frequencies = (
        12.5,
        25,
        50,
        75,
        100,
        125,
        150,
        175,
        200,
        212.5,
        225,
        237.5,
        250,
        275,
        300,
        350,
        400,
        500,
        700,
        1000,
    )
    # Distinct phases keep the channels from collapsing to one signal.
    phases = [[rng.randrange(4) for _ in frequencies] for _ in range(channels)]
    data = array.array("h")
    for n in range(16384):
        values = []
        for hz in frequencies:
            angle = math.tau * n * hz / rate
            c, s = math.cos(angle), math.sin(angle)
            values.append((c, -s, -c, s))
        for phase in phases:
            data.append(round(1150 * sum(v[i] for v, i in zip(values, phase))))
    if sys.byteorder != "little":
        data.byteswap()
    return data.tobytes()


def source(rate, channels):
    """Deterministic encoder inputs, including a short surround stress signal."""
    if channels in (6, 8):
        return surround_source(rate, channels)
    rng = random.Random(719)
    data = array.array("h")
    for n in range(6 * rate):
        t = n / rate
        if t < 0.3 or t >= 5.7:
            pair = (0, 0)
        elif t < 3:
            phase = math.tau * (95 * t + 12 * t * t)
            s = int(
                6000 * math.sin(phase)
                + 3000 * math.sin(2 * phase)
                + 1500 * math.sin(5 * phase)
            )
            pair = (s, s if t < 1.5 else -s)
        elif t < 4:
            pair = (
                28000 if n % 1597 == 0 else 0,
                -27000 if n % 1831 == 0 else 0,
            )
        else:
            pair = (rng.randrange(-14000, 14000), rng.randrange(-14000, 14000))
        data.extend(pair[:channels])
    if sys.byteorder != "little":
        data.byteswap()
    return data.tobytes()


def read(data, kind, channels):
    values = array.array(kind, data)
    if sys.byteorder != "little":
        values.byteswap()
    if not values or len(values) % channels:
        raise ValueError("empty or incomplete audio")
    if kind == "f" and not all(map(math.isfinite, values)):
        raise ValueError("non-finite samples")
    if channels == 1:
        values = array.array(kind, (v for x in values for v in (x, x)))
    return values


def compare(raw, ref, channels, lossless):
    actual = read(raw, "f", 2)
    expected = read(ref, "h", channels)
    details = {}
    if channels in (6, 8):
        # Quantizing separate channels to S16 before downmixing can
        # clip them. Count endpoints without relaxing the comparison.
        details["reference_s16_endpoints"] = sum(
            x in (-32768, 32767) for x in expected
        )
        # Fold down the discrete reference after decoding. The center
        # feeds both sides, LFE is omitted, and surrounds stay on side.
        mixed = array.array("d")
        for i in range(0, len(expected), channels):
            l, r, center, _, rear_l, rear_r = expected[i : i + 6]
            if channels == 8:
                rear_l += expected[i + 6]
                rear_r += expected[i + 7]
            mixed.extend(
                (
                    l + (center + rear_l) / math.sqrt(2),
                    r + (center + rear_r) / math.sqrt(2),
                )
            )
        expected = mixed
    n = min(len(actual), len(expected))
    energy = sum(x * x for x in expected[:n])
    if not energy:
        raise ValueError("silent reference")
    delta = [a * 32768 - b for a, b in zip(actual, expected)]
    rms = math.sqrt(sum(d * d for d in delta) / energy)
    peak = max(map(abs, delta))
    # Never silently align away a skipped prefix or trim missing samples.
    good = len(actual) == len(expected) and (
        peak == 0 if lossless else rms < 0.01
    )
    return dict(
        decoded_frames=len(actual) // 2,
        reference_frames=len(expected) // 2,
        relative_rms=rms,
        peak_s16_error=peak,
        matches=good,
        **details,
    )


def invoke(cmd, directory, trace=None):
    result = subprocess.run(
        cmd, cwd=directory, capture_output=True, timeout=120
    )
    if trace is not None:
        for line in result.stderr.splitlines():
            if line.startswith(b"WMA_MODES "):
                modes = json.loads(line[10:])
                if not isinstance(modes, list) or not all(
                    isinstance(x, str) for x in modes
                ):
                    raise ValueError("invalid WMA mode report")
                trace["observed_modes"] = modes
    if result.returncode:
        detail = (result.stdout[-800:] + result.stderr[-1200:]).decode(
            errors="replace"
        )
        raise RuntimeError(
            f"{Path(cmd[0]).name} exited {result.returncode} {detail}"
        )
    return result.stdout


def audio_format(media):
    # Inspect the ASF stream properties independently so a substituted
    # codec or profile cannot accidentally count as a successful test.
    with media.open("rb") as src:
        header = src.read(30)
        if header[:16] != bytes.fromhex("3026b2758e66cf11a6d900aa0062ce6c"):
            return None
        size = int.from_bytes(header[16:24], "little")
        if not 30 <= size <= 16 * 1024 * 1024:
            return None
        data = src.read(size - 30)
    if len(data) != size - 30:
        return None
    found = None
    offset = 0
    while offset + 24 <= len(data):
        length = int.from_bytes(data[offset + 16 : offset + 24], "little")
        if length < 24 or offset + length > len(data):
            return None
        if data[offset : offset + 16] == bytes.fromhex(
            "9107dcb7b7a9cf118ee600c00c205365"
        ) and data[offset + 24 : offset + 40] == bytes.fromhex(
            "409e69f84d5bcf11a8fd00805f5c442b"
        ):
            if length < 78:
                return None
            n = int.from_bytes(data[offset + 64 : offset + 68], "little")
            if n < 18 or n > length - 78:
                return None
            fmt = data[offset + 78 : offset + 78 + n]
            if found is not None:
                return (
                    None  # The reader and player must compare the same stream.
                )
            found = wave_profile(fmt)
            if found is None:
                return None
        offset += length
    return found if offset == len(data) else None


def wave_profile(fmt):
    if len(fmt) < 18:
        return None
    tag, channels, rate = struct.unpack_from("<HHI", fmt)
    extra = struct.unpack_from("<H", fmt, 16)[0]
    if extra > len(fmt) - 18:
        return None
    if tag == 0xFFFE:
        if extra < 22 or fmt[26:40] != bytes.fromhex(
            "000000001000800000aa00389b71"
        ):
            return None
        tag = struct.unpack_from("<H", fmt, 24)[0]
        fmt = (
            struct.pack("<H", tag)
            + fmt[2:16]
            + struct.pack("<H", extra - 22)
            + fmt[40 : 18 + extra]
        )
    return (tag, rate, channels), fmt


def profile_details(info):
    result = dict(profile=info[0] if info else None)
    if not info:
        return result
    (tag, _, _), fmt = info
    result["bytes_per_second"], result["packet_bytes"] = struct.unpack_from(
        "<IH", fmt, 8
    )
    if tag == 0x162 and len(fmt) >= 36:
        result["extension_word"] = (
            f"0x{struct.unpack_from('<H', fmt, 34)[0]:04x}"
        )
    if tag == 0x160:
        flags = struct.unpack_from("<H", fmt, 20)[0] if len(fmt) >= 22 else 0
        result.update(
            wma1_flags=flags,
            variable_windows=bool(flags & 4),
            reservoir=bool(flags & 2),
            exponents="VLC" if flags & 1 else "LSP",
        )
    return result


def band_errors(raw, reference):
    """Compare synchronized stereo PCM above and below one quarter of the rate."""
    actual = read(raw, "f", 2)
    expected = read(reference, "h", 2)
    if len(actual) != len(expected) or len(actual) < 128:
        return None
    # A 63-tap symmetric half-band FIR. Omit zero taps and both edges.
    taps = [
        (
            2 * k,
            math.sin(math.pi * k / 2)
            / (math.pi * k)
            * (0.54 + 0.46 * math.cos(math.pi * k / 31)),
        )
        for k in range(1, 32, 2)
    ]
    norm = 0.5 + 2 * sum(w for _, w in taps)
    energy = [[0.0, 0.0, 0.0] for _ in range(2)]
    count = len(actual) - 124
    for i in range(62, len(actual) - 62):
        a = actual[i] * 0.5
        b = expected[i] * 0.5
        for k, weight in taps:
            a += (actual[i - k] + actual[i + k]) * weight
            b += (expected[i - k] + expected[i + k]) * weight
        a /= norm
        b /= norm * 32768
        for band, x, y in (
            (0, a, b),
            (1, actual[i] - a, expected[i] / 32768 - b),
        ):
            energy[band][0] += x * x
            energy[band][1] += y * y
            energy[band][2] += (x - y) ** 2
    return {
        label: dict(
            player_rms=math.sqrt(x / count),
            reference_rms=math.sqrt(y / count),
            error_rms=math.sqrt(error / count),
        )
        for label, (x, y, error) in zip(("below_8k", "above_8k"), energy)
    }


def digest(path):
    checksum = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(block)
    return checksum.hexdigest()


def capture_fixture(folder, name, media):
    case = CASES[name]
    info = audio_format(media)
    if not info or info[0] != case[:3]:
        raise ValueError(f"input does not match {name}")
    directory = folder / name
    directory.mkdir()
    target = directory / "sample.wma"
    shutil.copyfile(media, target)
    log = invoke(
        [folder / "windows_wma.exe", "--reference", *map(str, case[1:3])],
        directory,
    )
    (directory / "profile.txt").write_bytes(log)
    metadata = dict(
        source="windows-decoder",
        sample_sha256=digest(target),
        reference_sha256=digest(directory / "reference.s16"),
    )
    catalog = {name: {"formats": [metadata]}}
    (directory / "generated.json").write_text(
        json.dumps(metadata) + "\n", encoding="utf-8"
    )
    (folder / "formats.json").write_text(
        json.dumps(catalog, indent=2) + "\n", encoding="utf-8"
    )
    return catalog


def replay(directory, examples, case):
    tag, _, channels = case[:3]
    suffix = ".exe" if os.name == "nt" else ""
    media = directory / "sample.wma"
    reference = (directory / "reference.s16").read_bytes()
    info = audio_format(media)
    result = profile_details(info)
    if len(case) == 6:
        result["requested_class"] = case[5]
    if tag == 0x163:
        original = (directory / "source.s16").read_bytes()
        result["reference_matches_source"] = reference == original
        reference = original
    for tool in ["pcm", "seek"]:
        try:
            cmd = [examples / (tool + suffix), media]
            if tool == "pcm":
                out = invoke(cmd + ["--wma-modes"], directory, result)
                result.update(compare(out, reference, channels, tag == 0x163))
                if result["profile"] == (0x162, 32000, 2):
                    result["bands"] = band_errors(out, reference)
            else:
                invoke([cmd[0], "--exact-audio", media], directory)
                result["seek"] = True
        except (
            ValueError,
            RuntimeError,
            OSError,
            subprocess.TimeoutExpired,
        ) as error:
            result[tool + "_error"] = str(error)
    result["passed"] = bool(
        result["profile"] == case[:3]
        and result.get("matches")
        and result.get("seek")
        and result.get("reference_matches_source", True)
    )
    # A close match on a quiet input cannot prove reconstruction.
    if result.get(
        "extension_word"
    ) == "0x20c6" or "pro-base-only" in result.get("observed_modes", []):
        result.update(passed=False, limitation="base audio only")
    check_class(result)
    return result


def check_class(result):
    # A driver can accept the property yet silently emit speech. Require
    # positive trace evidence before accepting forced class comparisons.
    mode = result.get("requested_class")
    if mode not in ("music", "speech"):
        return
    modes = set(result.get("observed_modes", []))
    speech = bool(modes & {"voice-noise", "voice-fixed", "voice-adaptive"})
    music = "voice-music" in modes
    result["class_matches"] = (
        music and not speech if mode == "music" else speech and not music
    )
    result["passed"] &= result["class_matches"]


def coverage(report, required):
    # A parser can recognize a mode before rejecting its payload. Only
    # credit modes from complete comparisons that also passed seeking.
    verified = {}
    failed = {}
    for name, case in report.items():
        target = verified if case["passed"] else failed
        for mode in case.get("observed_modes", []):
            target.setdefault(mode, []).append(name)
    unseen = set(required) - verified.keys() - failed.keys()
    return dict(
        verified_by=verified,
        observed_in_failures=failed,
        never_observed=sorted(unseen),
        missing=sorted(set(required) - verified.keys()),
        untraced=[
            name
            for name, case in report.items()
            if "observed_modes" not in case
        ],
    )


def check_profiles():
    pro = struct.pack(
        "<HHIIHHHHIIII",
        0x162,
        2,
        32000,
        4000,
        1536,
        16,
        18,
        16,
        3,
        0,
        0,
        0x20C60060,
    )
    wrapped = (
        struct.pack("<H", 0xFFFE)
        + pro[2:16]
        + struct.pack("<HHI", 40, 16, 3)
        + bytes.fromhex("6201000000001000800000aa00389b71")
        + pro[18:]
    )
    if (
        wave_profile(wrapped) != wave_profile(pro)
        or profile_details(wave_profile(wrapped)).get("extension_word")
        != "0x20c6"
        or wave_profile(wrapped[:-1])
        or wave_profile(wrapped[:39] + b"X" + wrapped[40:])
    ):
        raise ValueError("incorrect extensible WMA format handling")
    for mode, seen, expected in [
        ("music", ["voice-fixed"], False),
        ("music", [], False),
        ("speech", ["voice-noise"], True),
        ("speech", ["voice-music"], False),
        ("music", ["voice-music"], True),
        ("music", ["voice-music", "voice-adaptive"], False),
    ]:
        record = dict(passed=True, requested_class=mode, observed_modes=seen)
        check_class(record)
        if record["passed"] != expected:
            raise ValueError(f"voice class validation failed {record}")
        record["passed"] = False
        check_class(record)
        if record["passed"]:
            raise ValueError(
                "mode detection overrode a failed decoder comparison"
            )


def check_surround():
    for name in ("pro51", "pro71"):
        _, rate, channels = CASES[name][:3]
        samples = source(rate, channels)
        if (
            len(samples) != 16384 * channels * 2
            or len(set(struct.unpack_from("<" + "h" * channels, samples))) < 2
        ):
            raise ValueError("invalid surround source")
        # Excite each speaker alone, including an LFE-only frame.
        ref = b"".join(
            struct.pack("<h", 8192 if i == j else 0)
            for i in range(channels)
            for j in range(channels)
        )
        k = math.sqrt(0.5)
        gains = [(1, 0), (0, 1), (k, k), (0, 0), (k, 0), (0, k), (k, 0), (0, k)]
        raw = b"".join(
            struct.pack("<ff", l / 4, r / 4) for l, r in gains[:channels]
        )
        clipped = struct.pack("<hh", 32767, -32768) + ref[4:]
        if (
            compare(raw, clipped, channels, False)["reference_s16_endpoints"]
            != 2
            or not compare(raw, ref, channels, False)["matches"]
            or compare(raw[:-8], ref, channels, False)["matches"]
            or compare(raw[8:] + raw[:8], ref, channels, False)["matches"]
        ):
            raise ValueError("incorrect surround downmix or length comparison")


def check_bands():
    # Two independent channels, one below and one above 8 kHz.
    # Remove only the high tone, then only the low tone.
    tones = [
        (
            round(8000 * math.sin(math.pi * i / 8)),
            round(8000 * math.sin(7 * math.pi * i / 8)),
        )
        for i in range(512)
    ]
    ref = b"".join(struct.pack("<hh", *pair) for pair in tones)
    for mute, band, other in [
        (0, "below_8k", "above_8k"),
        (1, "above_8k", "below_8k"),
    ]:
        raw = b"".join(
            struct.pack(
                "<ff", 0 if not mute else l / 32768, 0 if mute else r / 32768
            )
            for l, r in tones
        )
        stats = band_errors(raw, ref)
        if (
            stats[band]["error_rms"] < 0.1
            or stats[other]["error_rms"] > 0.001
            or band_errors(raw[:-8], ref) is not None
        ):
            raise ValueError(f"incorrect frequency separation {stats}")


def check_capture(directory, examples):
    # Stand in for the native reader with the existing test waveform.
    # Exercise capture bookkeeping and replay without invoking a Windows SDK.
    from unittest.mock import patch

    capture = directory / "captured"
    capture.mkdir()

    def stand_in(command, cwd):
        if command[1:] != ["--reference", "44100", "2"]:
            raise ValueError("unexpected reader options")
        shutil.copyfile(directory / "reference.s16", cwd / "reference.s16")
        return b"portable test"

    with patch(__name__ + ".invoke", stand_in):
        catalog = capture_fixture(capture, "legacy", directory / "sample.wma")
    if not run_cases(capture, examples, ["legacy"], catalog)["legacy"][
        "passed"
    ]:
        raise ValueError("portable capture replay failed")
    for filename in ("sample.wma", "reference.s16"):
        path = capture / "legacy" / filename
        original = path.read_bytes()
        path.write_bytes(original[:-1])
        result = run_cases(capture, examples, ["legacy"], catalog)["legacy"]
        if result["passed"] or filename not in result.get("error", ""):
            raise ValueError("changed capture was accepted")
        path.write_bytes(original)
    try:
        capture_fixture(capture, "pro32", directory / "sample.wma")
    except ValueError:
        pass
    else:
        raise ValueError("wrong profile accepted for capture")


def check_inventory(directory, examples, ff, pcm):
    # Exercise the inventory/replay contract with independent WMA1
    # files. These synthetic SDK rows check ordering, not Windows output.
    rows = format_rows(
        "codec 2 format 3 tag 0160 rate 44100 channels 2 bytes/sec 16000\n"
        "codec 2 format 7 tag 0160 rate 44100 channels 2 bytes/sec 24000\n",
        CASES["legacy"],
    )
    catalog = {"legacy": {"formats": rows}, "voice8": {"formats": []}}
    for i, entry in enumerate(rows):
        dest = directory / ("legacy" if not i else "legacy-format-1")
        dest.mkdir()
        (dest / "generated.json").write_text(
            json.dumps(entry), encoding="utf-8"
        )
        if i == 0:
            for file in ("sample.wma", "reference.s16"):
                (dest / file).write_bytes((directory / file).read_bytes())
        else:
            invoke(
                ff
                + [
                    "-f",
                    "s16le",
                    "-ar",
                    "44100",
                    "-ac",
                    "2",
                    "-i",
                    "../source.s16",
                    "-c:a",
                    "wmav1",
                    "-b:a",
                    "192k",
                    "sample.wma",
                ],
                dest,
            )
            invoke(
                ff + ["-i", "sample.wma", "-f", "s16le", "reference.s16"], dest
            )
    results = run_cases(directory, examples, catalog, catalog)
    if [x["stage"] for x in results.values()] != [
        "verified",
        "verified",
        "unavailable",
    ] or results["legacy-format-1"]["encoder"]["format"] != 7:
        raise ValueError(f"unexpected inventory results {results}")
    # Matching PCM and a matching media tag are insufficient if both
    # the sample and reference came from another encoder selection.
    swapped = dict(rows[1], bytes_per_second=rows[0]["bytes_per_second"])
    (dest / "generated.json").write_text(json.dumps(swapped), encoding="utf-8")
    other = {"legacy": {"formats": [rows[0], swapped]}}
    mismatch = run_cases(directory, examples, ["legacy"], other)[
        "legacy-format-1"
    ]
    if (
        mismatch["passed"]
        or not mismatch["matches"]
        or "byte rate" not in mismatch.get("error", "")
    ):
        raise ValueError(f"wrong CBR selection accepted {mismatch}")
    (dest / "source.s16").write_bytes(pcm)
    (dest / "profile.txt").write_text("encoder test", encoding="ascii")
    metadata = dict(rows[1], sha256=fixture_digests(dest))
    (dest / "generated.json").write_text(json.dumps(metadata), encoding="utf-8")
    if not run_cases(directory, examples, ["legacy"], catalog)[
        "legacy-format-1"
    ]["passed"]:
        raise ValueError("generated fixture digests rejected")
    for filename in metadata["sha256"]:
        path = dest / filename
        original = path.read_bytes()
        path.write_bytes(original[:-1])
        damaged = run_cases(directory, examples, ["legacy"], catalog)[
            "legacy-format-1"
        ]
        if damaged["passed"] or "checksum" not in damaged.get("error", ""):
            raise ValueError(f"changed {filename} accepted")
        path.write_bytes(original)
    (dest / "generated.json").write_text(json.dumps(rows[0]), encoding="utf-8")
    (directory / "legacy" / "reference.s16").unlink()
    broken = run_cases(directory, examples, ["legacy"], catalog)
    if [x["stage"] for x in broken.values()] != ["fixture", "generation"]:
        raise ValueError("incomplete or mismatched fixture accepted")


def check_rejections(directory, examples):
    missed = coverage(
        {"bad": dict(passed=False, observed_modes=["pro-long-span"])},
        ["pro-custom-stereo", "pro-long-span"],
    )
    if (
        missed["never_observed"] != ["pro-custom-stereo"]
        or missed["verified_by"]
        or missed["observed_in_failures"] != {"pro-long-span": ["bad"]}
        or len(missed["missing"]) != 2
    ):
        raise ValueError("unverified modes counted as coverage")
    wrong = replay(directory, examples, CASES["pro"])
    if wrong["passed"]:
        raise ValueError("wrong codec unexpectedly accepted")
    (directory / "sample.wma").write_bytes(b"truncated")
    invalid = replay(directory, examples, CASES["legacy"])
    if (
        invalid["passed"]
        or "pcm_error" not in invalid
        or "seek_error" not in invalid
    ):
        raise ValueError("truncated fixture unexpectedly accepted")


def check_invalid_modes(directory, examples, width, data):
    # Turn on reset and arithmetic coding in the first frame. The
    # truncated predictor description must never count as coverage.
    offset = 6 + 2 * width + 2
    for bit in (offset, offset + 1):
        data[bit // 8] |= 128 >> (bit % 8)
    wave = bytearray((directory / "literal.wav").read_bytes())
    wave[-len(data) :] = data
    (directory / "invalid.wav").write_bytes(wave)
    observed = {}
    try:
        tool = "pcm.exe" if os.name == "nt" else "pcm"
        invoke(
            [examples / tool, "invalid.wav", "--wma-modes"], directory, observed
        )
    except RuntimeError:
        if observed.get("observed_modes") != ["lossless-arithmetic"]:
            raise ValueError(f"missing arithmetic diagnostic {observed}")
    else:
        raise ValueError("invalid predictor unexpectedly accepted")
    # A valid Voice packet header followed by a music marker
    # with no valid payload must never count as verified coverage.
    private = bytearray(46)
    groups = "".join(f"{j // 3:03b}" for j in range(17))
    private[22:29] = int(groups.ljust(56, "0"), 2).to_bytes(7, "big")
    fmt = struct.pack("<HHIIHHH", 10, 1, 8000, 1000, 60, 16, 46) + private
    packet = int("00000000001".ljust(480, "0"), 2).to_bytes(60, "big")
    body = (
        b"WAVEfmt "
        + struct.pack("<I", len(fmt))
        + fmt
        + b"data"
        + struct.pack("<I", len(packet))
        + packet
    )
    (directory / "music-marker.wav").write_bytes(
        b"RIFF" + struct.pack("<I", len(body)) + body
    )
    observed = {}
    try:
        invoke(
            [examples / tool, "music-marker.wav", "--wma-modes"],
            directory,
            observed,
        )
    except RuntimeError:
        if observed.get("observed_modes") != ["voice-music"]:
            raise ValueError(f"missing music diagnostic {observed}")
    else:
        raise ValueError("invalid music payload unexpectedly accepted")


def check_lossless(directory, examples, pcm, ff):
    # Encode known literal blocks locally. The remuxer only wraps ASF.
    n = 2048
    stride = n * 4 + 32
    width = (stride * 8).bit_length()
    fmt = struct.pack(
        "<HHIIHHHHIIII",
        0x163,
        2,
        44100,
        stride * 44100 // n,
        stride,
        16,
        18,
        16,
        3,
        0,
        0,
        64,
    )
    audio = pcm[44100 * 4 : 44100 * 4 + 4 * n * 4]
    data = bytearray()
    for i in range(4):
        frame = struct.unpack_from("<4096H", audio, i * n * 4)
        bits = (
            "00010"
            + "".join(f"{v:016b}" for v in frame[::2] + frame[1::2])
            + "00"
        )
        packet = (
            f"{i:04b}00" + "0" * width + f"{len(bits) + width:0{width}b}" + bits
        )
        data.extend(
            int(packet.ljust(stride * 8, "0"), 2).to_bytes(stride, "big")
        )
    body = (
        b"WAVEfmt "
        + struct.pack("<I", len(fmt))
        + fmt
        + b"data"
        + struct.pack("<I", len(data))
        + data
    )
    (directory / "literal.wav").write_bytes(
        b"RIFF" + struct.pack("<I", len(body)) + body
    )
    (directory / "source.s16").write_bytes(audio)
    (directory / "reference.s16").write_bytes(audio)
    invoke(
        ff
        + [
            "-y",
            "-i",
            "literal.wav",
            "-c",
            "copy",
            "-bsf:a",
            "setts=ts=N*2048/44100/TB_OUT",
            "sample.wma",
        ],
        directory,
    )
    lossless = replay(directory, examples, CASES["lossless"])
    print(json.dumps(lossless))
    if not lossless["passed"]:
        raise ValueError("literal lossless comparison failed")
    (directory / "reference.s16").write_bytes(audio[:-2])
    short = replay(directory, examples, CASES["lossless"])
    if short["passed"]:
        raise ValueError("short reference unexpectedly accepted")
    if "observed_modes" in lossless:
        check_invalid_modes(directory, examples, width, data)
    return lossless, short


def self_test(examples, required=()):
    check_profiles()
    check_surround()
    check_bands()
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        pcm = source(44100, 2)
        (directory / "source.s16").write_bytes(pcm)
        floats = array.array("f", (x / 32768 for x in read(pcm, "h", 2)))
        if sys.byteorder != "little":
            floats.byteswap()
        if (
            not compare(floats.tobytes(), pcm, 2, True)["matches"]
            or compare(floats.tobytes()[8:], pcm, 2, True)["matches"]
            or compare(floats.tobytes(), pcm[::-1], 2, True)["matches"]
        ):
            raise ValueError("PCM comparison self-test failed")
        ff = ["ffmpeg", "-v", "error", "-xerror", "-nostdin"]
        invoke(
            ff
            + [
                "-f",
                "s16le",
                "-ar",
                "44100",
                "-ac",
                "2",
                "-i",
                "source.s16",
                "-c:a",
                "wmav1",
                "-b:a",
                "128k",
                "sample.wma",
            ],
            directory,
        )
        invoke(
            ff + ["-i", "sample.wma", "-f", "s16le", "reference.s16"], directory
        )
        valid = replay(directory, examples, CASES["legacy"])
        print(json.dumps(valid))
        if not valid["passed"]:
            raise ValueError("independent WMA1 comparison failed")
        check_capture(directory, examples)
        check_inventory(directory, examples, ff, pcm)
        check_rejections(directory, examples)
        lossless, short = check_lossless(directory, examples, pcm, ff)
        summary = coverage(
            {"valid": valid, "lossless": lossless, "short": short}, required
        )
        if "observed_modes" in lossless and summary["verified_by"] != {
            "lossless-literal": ["lossless"]
        }:
            raise ValueError(f"incorrect mode coverage {summary}")
        if summary["missing"]:
            raise ValueError(f"required modes missing {summary}")


def format_rows(log, case):
    """Validate SDK output before using its ordering for selection."""
    rows = []
    for line in log.splitlines():
        if line.startswith("requested WMA Voice class "):
            continue
        fields = line.split()
        if (
            fields[::2]
            != ["codec", "format", "tag", "rate", "channels", "bytes/sec"]
            or len(fields) != 12
        ):
            raise ValueError(f"invalid encoder format row {line!r}")
        codec, index, tag, rate, channels, speed = (
            int(value, 16 if i == 2 else 10)
            for i, value in enumerate(fields[1::2])
        )
        if (tag, rate, channels) != case[:3] or min(codec, index, speed) < 0:
            raise ValueError(f"unexpected encoder profile {line!r}")
        rows.append(dict(codec=codec, format=index, bytes_per_second=speed))
    if len({(row["codec"], row["format"]) for row in rows}) != len(rows):
        raise ValueError("duplicate encoder format")
    return rows


def inventory(folder, names, all_formats):
    catalog = {}
    for name in names:
        case = CASES[name]
        try:
            output = invoke(
                [folder / "windows_wma.exe", *map(str, case[:4]), "list"],
                folder,
            )
            rows = format_rows(output.decode("ascii"), case)
            catalog[name] = dict(formats=rows if all_formats else rows[:1])
        except (
            ValueError,
            RuntimeError,
            OSError,
            subprocess.TimeoutExpired,
        ) as error:
            catalog[name] = dict(error=str(error))
    (folder / "formats.json").write_text(
        json.dumps(catalog, indent=2) + "\n", encoding="utf-8"
    )
    return catalog


def generate_fixture(directory, case, expected):
    directory.mkdir()
    (directory / "source.s16").write_bytes(source(case[1], case[2]))
    cmd = [directory.parent / "windows_wma.exe", *map(str, case)]
    proc = subprocess.run(cmd, cwd=directory, capture_output=True, timeout=120)
    (directory / "profile.txt").write_bytes(proc.stdout + proc.stderr)
    if proc.returncode:
        detail = proc.stderr[-1200:].decode(errors="replace")
        raise RuntimeError(f"SDK exited {proc.returncode} {detail}")
    if format_rows(proc.stdout.decode("ascii"), case) != [expected]:
        raise ValueError("selected encoder format changed after enumeration")
    metadata = dict(expected, sha256=fixture_digests(directory))
    (directory / "generated.json").write_text(
        json.dumps(metadata) + "\n", encoding="utf-8"
    )


def fixture_digests(directory):
    return {
        name: digest(directory / name)
        for name in ("sample.wma", "source.s16", "reference.s16", "profile.txt")
    }


def saved_metadata(directory, expected):
    if not isinstance(expected, dict):
        raise ValueError("invalid encoder metadata")
    saved = json.loads(
        (directory / "generated.json").read_text(encoding="utf-8")
    )
    if not isinstance(saved, dict):
        raise ValueError("invalid generated fixture metadata")
    checksums = saved.pop("sha256", None)
    if saved != expected:
        raise ValueError("fixture differs from format inventory")
    return saved, checksums


def verify_fixture(directory, saved, checksums):
    if checksums is not None and checksums != fixture_digests(directory):
        raise ValueError("generated fixture checksum mismatch")
    if saved.get("source") == "windows-decoder":
        for filename, field in (
            ("sample.wma", "sample_sha256"),
            ("reference.s16", "reference_sha256"),
        ):
            if digest(directory / filename) != saved.get(field):
                raise ValueError(f"{filename} differs from Windows capture")


def check_case(directory, examples, case, expected, generate, verify):
    stage = "generation"
    try:
        if generate:
            generate_fixture(directory, case, expected)
        if verify:
            saved, checksums = saved_metadata(directory, expected)
            stage = "fixture"
            verify_fixture(directory, saved, checksums)
        stage = "fixture"
        result = replay(directory, examples, case)
        # For constant-rate formats the encoder's selected byte rate
        # must survive muxing. VBR rates can change after encoding.
        if (
            expected
            and not case[3]
            and "bytes_per_second" in expected
            and result.get("bytes_per_second") != expected["bytes_per_second"]
        ):
            result.update(
                passed=False,
                error="ASF byte rate differs from encoder selection",
            )
        result["stage"] = "verified" if result["passed"] else "playback"
    except (
        ValueError,
        RuntimeError,
        OSError,
        subprocess.TimeoutExpired,
    ) as error:
        result = dict(passed=False, stage=stage, error=str(error))
    result["encoder"] = expected
    return result


def run_cases(folder, examples, names, catalog, generate=False, verbose=False):
    report = {}
    for name in names:
        entry = (
            catalog.get(name) if catalog is not None else {"formats": [None]}
        )
        if not isinstance(entry, dict) or not isinstance(
            entry.get("formats"), list
        ):
            reason = entry.get("error") if isinstance(entry, dict) else None
            report[name] = dict(
                passed=False,
                stage="inventory",
                error=reason or "missing format list",
            )
            continue
        if not entry["formats"]:
            report[name] = dict(
                passed=False,
                stage="unavailable",
                error="no matching installed format",
            )
            continue
        for ordinal, expected in enumerate(entry["formats"]):
            case = (*CASES[name][:4], ordinal, *CASES[name][5:])
            key = name if not ordinal else f"{name}-format-{ordinal}"
            directory = folder / key
            result = check_case(
                directory,
                examples,
                case,
                expected,
                generate,
                catalog is not None,
            )
            report[key] = result
            if verbose:
                print(key, result, flush=True)
    return report


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "mode", choices=["generate", "capture", "replay", "self-test"]
    )
    parser.add_argument("directory", nargs="?", type=Path)
    parser.add_argument(
        "--input", type=Path, help="existing short ASF signal for capture"
    )
    parser.add_argument(
        "--examples", type=Path, default=ROOT / "target/release/examples"
    )
    parser.add_argument(
        "--all-formats",
        action="store_true",
        help="generate every matching installed format per selected case",
    )
    parser.add_argument("--case", choices=list(CASES), action="append")
    parser.add_argument(
        "--require-mode",
        action="append",
        default=[],
        metavar="MODE",
        help="require a passing fixture with this decoder mode (repeatable)",
    )
    args = parser.parse_args()
    if args.mode == "capture":
        if (
            not args.input
            or not args.input.is_file()
            or not args.case
            or len(args.case) != 1
        ):
            parser.error("capture requires --input and one --case")
        if CASES[args.case[0]][0] == 0x163:
            parser.error(
                "lossless verification also needs source PCM, use generate"
            )
    elif args.input:
        parser.error("--input requires capture")
    if args.all_formats and args.mode != "generate":
        parser.error(
            "--all-formats applies to generation only, replay uses formats.json"
        )
    return parser, args


def open_inventory(parser, args, folder):
    names = tuple(dict.fromkeys(args.case or DEFAULT_CASES))
    catalog = None
    if args.mode == "generate":
        catalog = inventory(folder, names, args.all_formats)
    elif args.mode == "capture":
        try:
            catalog = capture_fixture(folder, names[0], args.input)
        except (
            OSError,
            ValueError,
            RuntimeError,
            subprocess.TimeoutExpired,
        ) as error:
            parser.error(f"Windows reference capture failed: {error}")
    elif (folder / "formats.json").is_file():
        try:
            catalog = json.loads(
                (folder / "formats.json").read_text(encoding="utf-8")
            )
        except (OSError, ValueError) as error:
            parser.error(f"cannot read fixture inventory {error}")
        if (
            not isinstance(catalog, dict)
            or not catalog
            or not catalog.keys() <= CASES.keys()
        ):
            parser.error("invalid fixture inventory")
        if not args.case:
            names = tuple(catalog)
    return names, catalog


def main():
    parser, args = arguments()
    examples = args.examples.resolve()
    if args.mode == "self-test":
        self_test(examples, args.require_mode)
        return 0
    if not args.directory:
        parser.error("specify a fixture directory")
    folder = args.directory.resolve()
    if args.mode in ("generate", "capture"):
        if os.name != "nt":
            parser.error(
                "generation and capture need a Windows SDK Developer Command Prompt"
            )
        folder.mkdir(parents=True, exist_ok=False)
        invoke(
            [
                "cl",
                "/nologo",
                "/EHsc",
                "/std:c++17",
                "/O2",
                Path(__file__).with_suffix(".cpp").resolve(),
                "wmvcore.lib",
                "ole32.lib",
            ],
            folder,
        )
    elif not folder.is_dir():
        parser.error("missing fixture directory")
    names, catalog = open_inventory(parser, args, folder)
    report = run_cases(
        folder, examples, names, catalog, args.mode == "generate", verbose=True
    )
    for key, result in report.items():
        if result["stage"] in ("inventory", "unavailable"):
            print(key, result)
    summary = coverage(report, args.require_mode)
    for filename, content in (
        ("results.json", report),
        ("coverage.json", summary),
    ):
        data = json.dumps(content, indent=2) + "\n"
        (folder / filename).write_text(data, encoding="utf-8")
        if args.mode in ("generate", "capture"):
            (folder / ("generation-" + filename)).write_text(
                data, encoding="utf-8"
            )
    print("Coverage", summary)
    return int(
        bool(summary["missing"])
        or not all(x["passed"] for x in report.values())
    )


if __name__ == "__main__":
    sys.exit(main())
