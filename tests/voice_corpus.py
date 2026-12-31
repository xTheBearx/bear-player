"""Check the seven Windows Voice test files from WaxFlow at 689f5a7.

Run with codec/wmavoice/testdata/corpus as the directory argument.
Requires the release pcm and seek examples and ffmpeg on PATH.
"""

import argparse
import tempfile
import os
import sys
from struct import pack, unpack_from
from pathlib import Path
import subprocess
import math
import array
from typing import NamedTuple


def packet_frames(path, stride):
    raw = subprocess.check_output(
        [
            "ffmpeg",
            "-v",
            "error",
            "-i",
            path,
            "-map",
            "0:a:0",
            "-c",
            "copy",
            "-f",
            "data",
            "-",
        ],
        timeout=60,
    )
    assert len(raw) % stride == 0
    packets = []
    for i in range(0, len(raw), stride):
        bits = f"{int.from_bytes(raw[i : i + stride], 'big'):0{8 * stride}b}"
        end = 11 + (8 * stride - 1).bit_length()
        count = int(bits[5:11], 2)
        carry = int(bits[11:end], 2)
        assert 0 < count < 63
        if carry:
            packets[-1][2] += bits[end : end + carry]
        packets.append([bits[4], count, bits[end + carry :]])
    return packets


def payload_bits(mode, span, limit):
    if mode < 2:
        return (8, 28)[mode]
    if mode == 2:
        return (span - 1).bit_length() + 54
    blocks = 2 if mode <= 4 else 4 if mode <= 7 else 2 << ((mode - 8) // 3)
    count_pos = 5 + (0, 2, 5)[(mode + 1) % 3]
    size = blocks * (12 + count_pos * (6 - blocks.bit_length()))
    if mode < 8:
        return size + (span - 1).bit_length()
    return (
        size
        + (limit - 1).bit_length()
        + (blocks - 1) * (((span >> 7) << 5) - 1).bit_length()
    )


class VoiceFormat(NamedTuple):
    wide: bool
    codes: dict
    span: int
    limit: int


def _mode_codes(fmt):
    codes = {}
    table = f"{int.from_bytes(fmt[40:47], 'big'):056b}"
    for mode in range(17):
        slot = 3 * int(table[3 * mode : 3 * mode + 3], 2)
        while slot in codes:
            slot += 1
        codes[slot] = mode
    return codes


def _pitch_range(rate):
    low = rate * 25 // 10000
    high = (rate * 185 + 5000) // 10000
    span = high - low
    limit = high + span * 44 // 64 + 2 * (span * 25 // 64) - 4 * low
    return span, limit


def _payload_end(bits, pos, profile):
    _, codes, span, limit = profile
    code = 0
    for _ in range(7):
        pair = int(bits[pos : pos + 2], 2)
        code += pair
        pos += 2
        if pair < 3:
            break
    mode = codes[code]
    pos += payload_bits(mode, span, limit)
    return pos


def _frame_end(bits, pos, residual, profile):
    wide = profile.wide
    assert bits[pos] == "1"
    pos += 14 if bits[pos + 1] == "1" else 2
    if residual == "1":
        pos += 60 if wide else 48
    for _ in range(3):
        if residual == "0":
            pos += 34 if wide else 24
        pos = _payload_end(bits, pos, profile)
    assert pos <= len(bits)
    return pos


def _wave_body(fmt, data):
    fmt[12:14] = pack("<H", 160)
    body = (
        b"WAVEfmt "
        + pack("<I", len(fmt))
        + fmt
        + b"data"
        + pack("<I", len(data))
        + data
    )
    return body


def repack_voice(path):
    # Only for the original short Windows ASF test signals. Extract the
    # encoded packets without decoding. Keep the encoder's private data.
    asf = path.read_bytes()
    audio = bytes.fromhex("9107dcb7b7a9cf118ee600c00c205365")
    offset = asf.index(audio) + 78
    fmt = bytearray(asf[offset : offset + 64])
    rate = unpack_from("<I", fmt, 4)[0]
    stride = unpack_from("<H", fmt, 12)[0]
    wide = bool(fmt[37] & 16)
    codes = _mode_codes(fmt)

    # Use one superframe per packet. No speech, gain or spectral fields
    # change. This avoids the reference decoder's large-tail limitation.
    span, limit = _pitch_range(rate)
    profile = VoiceFormat(wide, codes, span, limit)
    data = _packets(packet_frames(path, stride), profile)
    body = _wave_body(fmt, data)
    return b"RIFF" + pack("<I", len(body)) + body


def _packets(frames, profile):
    data = bytearray()
    for residual, count, bits in frames:
        pos = 0
        for number in range(count):
            if number:
                assert bits[pos] == "0"
                pos += 1
            start = pos
            pos = _frame_end(bits, pos, residual, profile)
            header = f"{len(data) // 160 % 16:04b}{residual}000001" + "0" * 11
            packet = header + bits[start:pos]
            assert len(packet) <= 1280
            data.extend(int(packet.ljust(1280, "0"), 2).to_bytes(160, "big"))
    return data


SIGNALS = {
    "voice-8000-4k": 31863,
    "voice-8000-5k": 31863,
    "voice-8000-8k": 31863,
    "voice-11025-10k": 43917,
    "voice-16000-12k": 63727,
    "voice-16000-16k": 63727,
    "voice-22050-20k": 87833,
}


def _mono_error(sample, raw, frames):
    out = array.array("f", raw)
    ref = array.array(
        "f",
        subprocess.check_output(
            ["ffmpeg", "-v", "error", "-i", sample, "-f", "f32le", "-"],
            timeout=60,
        ),
    )
    if sys.byteorder != "little":
        out.byteswap()
        ref.byteswap()
    assert len(ref) == frames and len(out) == frames * 2
    assert out[::2] == out[1::2]
    errors = [x - y for x, y in zip(out[::2], ref, strict=True)]
    peak = max(map(abs, errors))
    relative = math.sqrt(
        sum(x * x for x in errors) / sum(x * x for x in ref)
    )
    return peak, relative


def check(path, frames, examples, tmp):
    suffix = ".exe" if os.name == "nt" else ""
    pcm = examples / ("pcm" + suffix)
    seek = examples / ("seek" + suffix)
    original = subprocess.check_output([pcm, path], timeout=60)
    assert len(original) == frames * 8
    wav = bytearray(repack_voice(path))
    plain = tmp / "plain.wav"
    enhanced = tmp / "enhanced.wav"
    enhanced.write_bytes(wav)
    wav[56] &= 254
    plain.write_bytes(wav)
    subprocess.run(
        [seek, "--exact-audio", path, enhanced, plain], check=True, timeout=60
    )
    for sample in (plain, enhanced):
        raw = subprocess.check_output([pcm, sample], timeout=60)
        if sample == enhanced:
            assert raw == original, path
        peak, relative = _mono_error(sample, raw, frames)
        print(
            path.name,
            sample.stem,
            frames,
            f"relative RMS {relative:.6g}, peak {peak:.6g}",
        )
        if sample == plain:
            assert relative < 0.00001 and peak < 0.00002
        else:
            assert relative < 0.0003 and peak < 0.001


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument(
        "--examples",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "target/release/examples",
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        for stem, frames in SIGNALS.items():
            check(
                args.directory / (stem + ".wma"),
                frames,
                args.examples,
                Path(directory),
            )
