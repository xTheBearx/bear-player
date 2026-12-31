"""Replay original Windows encoder test signals from a local WaxFlow checkout.

Use codec/{wmapro,wmalossless}/testdata/corpus at
689f5a78b526cf996a783dae16ff93848e9cf969.
The test never downloads media. FFmpeg supplies decoded channels, independently
mixed here to match Bear Player's stereo speaker routing.
"""

import argparse
import array
import math
import os
from pathlib import Path
import subprocess
import sys
from struct import pack
from tempfile import TemporaryDirectory

PRO = {
    # Reference and player both decode the low-rate base layer only.
    "pro-32000-2ch-16-32k": (2, 49152),
    "pro-44100-2ch-16-128k": (2, 65536),
    "pro-44100-2ch-16-128k-tonal": (2, 99488),
    "pro-44100-6ch-16-128k": (6, 65536),
    "pro-44100-6ch-16-128k-long": (6, 16384),
    "pro-48000-6ch-24-384k": (6, 65536),
    "pro-48000-8ch-16-128k": (8, 65536),
    "pro-96000-2ch-24-384k": (2, 131072),
}

LOSSLESS = {
    "ll-44100-2ch-16": (2, 16384),
    "ll-44100-2ch-16-dup": (2, 16384),
    "ll-44100-2ch-16-skip": (2, 15000),
    "ll-44100-2ch-24": (2, 16384),
    "ll-44100-2ch-24-pad": (2, 16384),
    "ll-48000-6ch-24": (6, 8192),
}

# Smaller packet sizes chosen to put a complete continuation packet
# between the first and last bits of at least one Windows frame.
SPAN_STRIDES = {
    "pro-32000-2ch-16-32k": 512,
    "pro-44100-6ch-16-128k-long": 4096,
    "pro-44100-2ch-16-128k": 1024,
    "pro-44100-2ch-16-128k-tonal": 2065,
    "pro-44100-6ch-16-128k": 2158,
    "pro-48000-6ch-24-384k": 4096,
    "pro-48000-8ch-16-128k": 2048,
    "pro-96000-2ch-24-384k": 4096,
}


def saturated_tail(path, final, counts, joined):
    carry, length = counts
    if (
        path.stem != "pro-44100-6ch-16-128k-long"
        or carry != length
        or not final
    ):
        raise ValueError("unexpected saturated continuation")
    # Measured length including prefix and trailer, from section
    # 4.4 of WaxFlow's docs/notes/wma-pro-bitstream.md.
    length = 50294
    if len(joined) < length or "1" in joined[length:]:
        raise ValueError("unexpected 5.1 tail or padding")
    return length


def _continuation(path, pending, payload, mode):
    final, carry, stride = mode
    width = (stride * 8).bit_length()
    length = int(pending[:width], 2)
    joined = pending + payload[:carry]
    if len(joined) < length:
        raise ValueError("incomplete frame")
    saturated = length == stride * 8
    if saturated:
        length = saturated_tail(path, final, (carry, length), joined)
    return joined[width : length - 1], saturated


def _frame_bits(payload, width, stride, frames):
    while payload:
        length = int(payload[:width], 2)
        if not length and "1" not in payload:
            break
        if not width + 1 < length <= stride * 8:
            raise ValueError("unexpected frame size")
        if length > len(payload):
            return payload
        frames.append(payload[width : length - 1])
        if payload[length - 1] == "0":
            break
        payload = payload[length:]
    return ""


def split_frames(path, raw, stride):
    width = (stride * 8).bit_length()
    frames = []
    pending = ""
    saturated = False
    for offset in range(0, len(raw), stride):
        word = int.from_bytes(raw[offset : offset + stride], "big")
        packet = f"{word:0{stride * 8}b}"
        carry = int(packet[6 : 6 + width], 2)
        payload = packet[6 + width :]
        if bool(carry) != bool(pending):
            raise ValueError("unexpected continuation")
        if pending:
            final = offset + stride == len(raw)
            mode = final, carry, stride
            frame, saturated = _continuation(path, pending, payload, mode)
            frames.append(frame)
        pending = _frame_bits(payload[carry:], width, stride, frames)
    if pending:
        raise ValueError("missing final packet")
    return frames, saturated


def _frame_lengths(frames, saturated, size, width):
    starts = [0]
    chunks = []
    for i, frame in enumerate(frames):
        length = width + len(frame) + 1
        prefix = size * 8 if saturated and i + 1 == len(frames) else length
        if prefix >= 1 << width or (prefix == size * 8 and length <= prefix):
            raise ValueError("frame does not fit new length field")
        starts.append(starts[-1] + length)
        chunks.append(
            f"{prefix:0{width}b}" + frame + str(int(i + 1 < len(frames)))
        )
    return starts, chunks


def repack(frames, saturated, size):
    # Rewrite only the size and next-frame flag. Preserve all audio bits.
    width = (size * 8).bit_length()
    capacity = size * 8 - 6 - width
    starts, chunks = _frame_lengths(frames, saturated, size, width)
    if not any(
        (b - 1) // capacity - a // capacity >= 2
        for a, b in zip(starts, starts[1:])
    ):
        raise ValueError("no frame spans three packets")
    bits = "".join(chunks)
    data = bytearray()
    for i, start in enumerate(range(0, len(bits), capacity)):
        carry = min(capacity, next(b for b in starts if b >= start) - start)
        if saturated and start + capacity >= len(bits):
            carry = size * 8
        header = f"{i % 16:04b}10{carry:0{width}b}"
        packet = header + bits[start : start + capacity].ljust(capacity, "0")
        data.extend(int(packet, 2).to_bytes(size, "big"))
    return data


def _encoded_wav(path):
    return subprocess.check_output(
        [
            "ffmpeg",
            "-nostdin",
            "-v",
            "error",
            "-i",
            path,
            "-c:a",
            "copy",
            "-f",
            "wav",
            "-",
        ],
        timeout=60,
    )


def reframe(path, size):
    wav = _encoded_wav(path)
    fmt = wav[20 : 20 + int.from_bytes(wav[16:20], "little")]
    if len(fmt) == 58 and fmt[:2] == b"\xfe\xff":
        # WAV uses WAVEFORMATEXTENSIBLE for high resolution or surround.
        fmt = fmt[24:26] + fmt[2:16] + pack("<H", 18) + fmt[40:]
    if len(fmt) != 36 or fmt[:2] != b"\x62\x01":
        raise ValueError("expected WMA Pro WAVEFORMATEX")
    raw = wav[wav.index(b"data\xff\xff\xff\xff", 56) + 8 :]
    stride = int.from_bytes(fmt[12:14], "little")
    frames, saturated = split_frames(path, raw, stride)
    data = repack(frames, saturated, size)
    fmt = fmt[:12] + pack("<H", size) + fmt[14:]
    body = (
        b"WAVEfmt "
        + pack("<I", len(fmt))
        + fmt
        + b"data"
        + pack("<I", len(data))
        + data
    )
    return b"RIFF" + pack("<I", len(body)) + body


def stereo(samples, channels):
    for i in range(0, len(samples), channels):
        left, right = samples[i : i + 2]
        if channels > 2:
            center, _, rear_l, rear_r = samples[i + 2 : i + 6]
            left += (center + rear_l) / math.sqrt(2)
            right += (center + rear_r) / math.sqrt(2)
        if channels == 8:
            left += samples[i + 6] / math.sqrt(2)
            right += samples[i + 7] / math.sqrt(2)
        yield left
        yield right


def _reference_pcm(path):
    return array.array(
        "f",
        subprocess.check_output(
            [
                "ffmpeg",
                "-nostdin",
                "-v",
                "error",
                "-i",
                path,
                "-f",
                "f32le",
                "-",
            ],
            timeout=60,
        ),
    )


def _peak_error(path, streams, channels, frames):
    out, ref = streams
    if len(out) != frames * 2 or len(ref) != frames * channels:
        raise ValueError(
            f"{path.name} expected {frames} frames, "
            f"got {len(out) // 2} and {len(ref) // channels}"
        )
    if (
        not all(map(math.isfinite, out))
        or not all(map(math.isfinite, ref))
        or not any(ref)
    ):
        raise ValueError(f"{path.name} invalid PCM")
    error = max(
        abs(a - b) for a, b in zip(out, stereo(ref, channels), strict=True)
    )
    exact = path.stem in LOSSLESS and channels == 2
    if error > (0.0 if exact else 0.000002):
        raise ValueError(f"{path.name} peak error {error}")
    return error


def _verify_repacked(path, examples, raw, scope):
    suffix = ".exe" if os.name == "nt" else ""
    sizes = [SPAN_STRIDES[path.stem]]
    if path.stem == "pro-44100-6ch-16-128k-long":
        sizes.extend([2048, 1024, 560])
    with TemporaryDirectory() as tmp:
        split = Path(tmp) / "split.wav"
        for size in sizes:
            split.write_bytes(reframe(path, size))
            if (
                subprocess.check_output(
                    [examples / ("pcm" + suffix), split], timeout=60
                )
                != raw
            ):
                raise ValueError(
                    f"{path.name} split PCM mismatch at {size} bytes"
                )
            subprocess.run(
                [examples / ("seek" + suffix), "--exact-audio", split],
                check=True,
                timeout=60,
            )
            print(
                f"{path.name}{scope} repacked at "
                f"{size} bytes, PCM and seeks OK",
                flush=True,
            )


def check(path, examples, channels, frames):
    suffix = ".exe" if os.name == "nt" else ""
    raw = subprocess.check_output(
        [examples / ("pcm" + suffix), path], timeout=60
    )
    out = array.array("f", raw)
    ref = _reference_pcm(path)
    if sys.byteorder != "little":
        out.byteswap()
        ref.byteswap()
    error = _peak_error(path, (out, ref), channels, frames)
    subprocess.run(
        [examples / ("seek" + suffix), "--exact-audio", path],
        check=True,
        timeout=60,
    )
    scope = " (base layer only)" if path.stem == "pro-32000-2ch-16-32k" else ""
    if path.stem in PRO:
        _verify_repacked(path, examples, raw, scope)
    print(
        f"{path.name}{scope} {frames} frames, peak error {error:.3g}, seek OK",
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument(
        "--examples",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "target/release/examples",
    )
    parser.add_argument("--lossless", action="store_true")
    args = parser.parse_args()
    for stem, (channels, frames) in (
        LOSSLESS if args.lossless else PRO
    ).items():
        check(args.directory / (stem + ".wma"), args.examples, channels, frames)
