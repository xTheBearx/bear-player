"""Self-test the Windows Media comparator without requiring the Windows SDK."""

import array
import json
import math
import os
from pathlib import Path
import shutil
import struct
import sys
import tempfile

from . import fixtures
from .compare import (
    band_errors,
    check_class,
    compare,
    coverage,
    invoke,
    profile_details,
    read,
    replay,
    source,
    wave_profile,
)
from .fixtures import CASES, FixtureRun, fixture_digests, format_rows, run_cases


def _replay_cases(folder, examples, names, catalog):
    return run_cases(FixtureRun(folder, examples, catalog), names)


def stereo_format(tag, rate, packet, flags):
    """Pack a 16-bit stereo WMA Pro or Lossless stream descriptor."""
    speed, stride = packet
    return struct.pack(
        "<HHIIHHHHIIII",
        tag, 2, rate, speed, stride, 16, 18, 16, 3, 0, 0, flags,
    )


def write_wave(path, fmt, data):
    """Wrap test packets in a minimal WAV without touching their contents."""
    body = (
        b"WAVEfmt "
        + struct.pack("<I", len(fmt))
        + fmt
        + b"data"
        + struct.pack("<I", len(data))
        + data
    )
    path.write_bytes(b"RIFF" + struct.pack("<I", len(body)) + body)


def check_profiles():
    pro = stereo_format(0x162, 32000, (4000, 1536), 0x20C60060)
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
    _check_voice_classes()


def _check_voice_classes():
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
        _check_downmix(channels)


def _check_downmix(channels):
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


def _capture_example(directory):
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

    with patch.object(fixtures, "invoke", stand_in):
        catalog = fixtures.capture_fixture(
            capture, "legacy", directory / "sample.wma"
        )
    return capture, catalog


def check_capture(directory, examples):
    capture, catalog = _capture_example(directory)
    if not _replay_cases(capture, examples, ["legacy"], catalog)["legacy"][
        "passed"
    ]:
        raise ValueError("portable capture replay failed")
    for filename in ("sample.wma", "reference.s16"):
        path = capture / "legacy" / filename
        original = path.read_bytes()
        path.write_bytes(original[:-1])
        result = _replay_cases(capture, examples, ["legacy"], catalog)["legacy"]
        if result["passed"] or filename not in result.get("error", ""):
            raise ValueError("changed capture was accepted")
        path.write_bytes(original)
    try:
        fixtures.capture_fixture(capture, "pro32", directory / "sample.wma")
    except ValueError:
        pass
    else:
        raise ValueError("wrong profile accepted for capture")


def encode_legacy(directory, ff, filename, bitrate):
    """Create independent WMA1 audio and a matching PCM reference."""
    invoke(
        ff
        + [
            "-f", "s16le", "-ar", "44100", "-ac", "2", "-i", filename,
            "-c:a", "wmav1", "-b:a", bitrate, "sample.wma",
        ],
        directory,
    )
    invoke(
        ff + ["-i", "sample.wma", "-f", "s16le", "reference.s16"], directory
    )


def _synthetic_catalog(directory, ff):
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
            encode_legacy(dest, ff, "../source.s16", "192k")
    return catalog


def _check_swapped_formats(directory, examples, rows):
    dest = directory / "legacy-format-1"
    # Matching PCM and a matching media tag are insufficient if both
    # the sample and reference came from another encoder selection.
    swapped = dict(rows[1], bytes_per_second=rows[0]["bytes_per_second"])
    (dest / "generated.json").write_text(json.dumps(swapped), encoding="utf-8")
    other = {"legacy": {"formats": [rows[0], swapped]}}
    mismatch = _replay_cases(directory, examples, ["legacy"], other)[
        "legacy-format-1"
    ]
    if (
        mismatch["passed"]
        or not mismatch["matches"]
        or "byte rate" not in mismatch.get("error", "")
    ):
        raise ValueError(f"wrong CBR selection accepted {mismatch}")


def _check_digests(directory, examples, catalog, pcm):
    dest = directory / "legacy-format-1"
    rows = catalog["legacy"]["formats"]
    (dest / "source.s16").write_bytes(pcm)
    (dest / "profile.txt").write_text("encoder test", encoding="ascii")
    metadata = dict(rows[1], sha256=fixture_digests(dest))
    (dest / "generated.json").write_text(json.dumps(metadata), encoding="utf-8")
    if not _replay_cases(directory, examples, ["legacy"], catalog)[
        "legacy-format-1"
    ]["passed"]:
        raise ValueError("generated fixture digests rejected")
    for filename in metadata["sha256"]:
        path = dest / filename
        original = path.read_bytes()
        path.write_bytes(original[:-1])
        damaged = _replay_cases(directory, examples, ["legacy"], catalog)[
            "legacy-format-1"
        ]
        if damaged["passed"] or "checksum" not in damaged.get("error", ""):
            raise ValueError(f"changed {filename} accepted")
        path.write_bytes(original)


def check_inventory(directory, examples, ff, pcm):
    catalog = _synthetic_catalog(directory, ff)
    rows = catalog["legacy"]["formats"]
    results = _replay_cases(directory, examples, catalog, catalog)
    if [x["stage"] for x in results.values()] != [
        "verified",
        "verified",
        "unavailable",
    ] or results["legacy-format-1"]["encoder"]["format"] != 7:
        raise ValueError(f"unexpected inventory results {results}")
    _check_swapped_formats(directory, examples, rows)
    _check_digests(directory, examples, catalog, pcm)
    dest = directory / "legacy-format-1"
    (dest / "generated.json").write_text(json.dumps(rows[0]), encoding="utf-8")
    (directory / "legacy" / "reference.s16").unlink()
    broken = _replay_cases(directory, examples, ["legacy"], catalog)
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
    _check_music_marker(directory, examples / tool)


def _check_music_marker(directory, tool):
    # A valid Voice packet header followed by a music marker
    # with no valid payload must never count as verified coverage.
    private = bytearray(46)
    groups = "".join(f"{j // 3:03b}" for j in range(17))
    private[22:29] = int(groups.ljust(56, "0"), 2).to_bytes(7, "big")
    fmt = struct.pack("<HHIIHHH", 10, 1, 8000, 1000, 60, 16, 46) + private
    packet = int("00000000001".ljust(480, "0"), 2).to_bytes(60, "big")
    write_wave(directory / "music-marker.wav", fmt, packet)
    observed = {}
    try:
        invoke(
            [tool, "music-marker.wav", "--wma-modes"],
            directory,
            observed,
        )
    except RuntimeError:
        if observed.get("observed_modes") != ["voice-music"]:
            raise ValueError(f"missing music diagnostic {observed}")
    else:
        raise ValueError("invalid music payload unexpectedly accepted")


def _literal_blocks(directory, pcm):
    # Encode known literal blocks locally. The remuxer only wraps ASF.
    n = 2048
    stride = n * 4 + 32
    width = (stride * 8).bit_length()
    fmt = stereo_format(0x163, 44100, (stride * 44100 // n, stride), 64)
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
    write_wave(directory / "literal.wav", fmt, data)
    (directory / "source.s16").write_bytes(audio)
    (directory / "reference.s16").write_bytes(audio)
    return audio, width, data


def check_lossless(directory, examples, pcm, ff):
    audio, width, data = _literal_blocks(directory, pcm)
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


def _check_pcm(pcm):
    floats = array.array("f", (x / 32768 for x in read(pcm, "h", 2)))
    if sys.byteorder != "little":
        floats.byteswap()
    if (
        not compare(floats.tobytes(), pcm, 2, True)["matches"]
        or compare(floats.tobytes()[8:], pcm, 2, True)["matches"]
        or compare(floats.tobytes(), pcm[::-1], 2, True)["matches"]
    ):
        raise ValueError("PCM comparison self-test failed")


def self_test(examples, required=()):
    check_profiles()
    check_surround()
    check_bands()
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        pcm = source(44100, 2)
        (directory / "source.s16").write_bytes(pcm)
        _check_pcm(pcm)
        ff = ["ffmpeg", "-v", "error", "-xerror", "-nostdin"]
        encode_legacy(directory, ff, "source.s16", "128k")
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
