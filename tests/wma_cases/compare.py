"""Compare decoded Windows Media audio against reference PCM and profiles."""

import array
import json
import math
import os
from pathlib import Path
import random
import struct
import subprocess
import sys


def surround_source(rate, channels):
    """End a multitone test abruptly to probe the encoder's final frame."""
    rng = random.Random(719)
    frequencies = (
        12.5, 25, 50, 75, 100, 125, 150, 175, 200, 212.5,
        225, 237.5, 250, 275, 300, 350, 400, 500, 700, 1000,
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


def _stereo_pair(n, rate, rng):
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
    return pair


def source(rate, channels):
    """Deterministic encoder inputs including surround sound."""
    if channels in (6, 8):
        return surround_source(rate, channels)
    rng = random.Random(719)
    data = array.array("h")
    for n in range(6 * rate):
        pair = _stereo_pair(n, rate, rng)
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


def _fold_down(expected, channels):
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
    return mixed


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
        expected = _fold_down(expected, channels)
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


def _record_modes(trace, stderr):
    for line in stderr.splitlines():
        if not line.startswith(b"WMA_MODES "):
            continue
        modes = json.loads(line[10:])
        if not isinstance(modes, list) or not all(
            isinstance(x, str) for x in modes
        ):
            raise ValueError("invalid WMA mode report")
        trace["observed_modes"] = modes


def invoke(cmd, directory, trace=None):
    result = subprocess.run(
        cmd, cwd=directory, capture_output=True, timeout=120
    )
    if trace is not None:
        _record_modes(trace, result.stderr)
    if result.returncode:
        detail = (result.stdout[-800:] + result.stderr[-1200:]).decode(
            errors="replace"
        )
        raise RuntimeError(
            f"{Path(cmd[0]).name} exited {result.returncode} {detail}"
        )
    return result.stdout


def _read_header(media):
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
    return data


def _stream_profile(data, offset, length):
    if length < 78:
        return None
    n = int.from_bytes(data[offset + 64 : offset + 68], "little")
    if n < 18 or n > length - 78:
        return None
    fmt = data[offset + 78 : offset + 78 + n]
    return wave_profile(fmt)


def audio_format(media):
    # Inspect the ASF stream properties independently so a substituted
    # codec or profile cannot accidentally count as a successful test.
    data = _read_header(media)
    if data is None:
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
            if found is not None:
                # Both readers must compare the same stream.
                return None
            found = _stream_profile(data, offset, length)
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


def _half_band_filter():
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
    return taps, norm


def band_errors(raw, reference):
    """Compare stereo PCM above and below a quarter of the sample rate."""
    actual = read(raw, "f", 2)
    expected = read(reference, "h", 2)
    if len(actual) != len(expected) or len(actual) < 128:
        return None
    energy = _band_energy(actual, expected)
    count = len(actual) - 124
    return {
        label: dict(
            player_rms=math.sqrt(x / count),
            reference_rms=math.sqrt(y / count),
            error_rms=math.sqrt(error / count),
        )
        for label, (x, y, error) in zip(("below_8k", "above_8k"), energy)
    }


def _band_energy(actual, expected):
    taps, norm = _half_band_filter()
    energy = [[0.0, 0.0, 0.0] for _ in range(2)]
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
    return energy


def _compare_pcm(out, case, reference, result):
    tag, _, channels = case[:3]
    result.update(compare(out, reference, channels, tag == 0x163))
    if result["profile"] == (0x162, 32000, 2):
        result["bands"] = band_errors(out, reference)


def _verify_replay(result, case):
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


def replay(directory, examples, case):
    tag = case[0]
    suffix = ".exe" if os.name == "nt" else ""
    media = directory / "sample.wma"
    reference = (directory / "reference.s16").read_bytes()
    result = profile_details(audio_format(media))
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
                _compare_pcm(out, case, reference, result)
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
    _verify_replay(result, case)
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
