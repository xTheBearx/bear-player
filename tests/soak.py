"""Generate a dense 4 GiB AVC I_PCM + AAC movie with NumPy and FFmpeg."""

from pathlib import Path
import subprocess as sp
import sys
import numpy as np


def ue(n):
    bits = bin(n + 1)[2:]
    return "0" * (len(bits) - 1) + bits


def pack(bits):
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


def _sequence_headers():
    start = b"\x00\x00\x00\x01"
    sps = (
        start
        + bytes([103, 100, 0, 52])
        + pack(
            ue(0)
            + ue(1)
            + ue(0) * 2
            + "00"
            + ue(0)
            + ue(2)
            + ue(1)
            + "0"
            + ue(59)
            + ue(33)
            + "11001"
        )
    )
    pps = (
        start
        + bytes([104])
        + pack(ue(0) * 2 + "00" + ue(0) * 3 + "000" + ue(0) * 3 + "1001")
    )
    return start, sps, pps


def _pixel_stream(seconds):
    src = sp.Popen(
        [
            "ffmpeg",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            f"testsrc2=s=960x544:r=20:d={seconds}",
            "-f",
            "rawvideo",
            "-",
        ],
        stdout=sp.PIPE,
    )
    return src


def _mux(path, seconds):
    mux = sp.Popen(
        [
            "ffmpeg",
            "-v",
            "error",
            "-r",
            "20",
            "-f",
            "h264",
            "-i",
            "-",
            "-f",
            "lavfi",
            "-i",
            f"sine=f=330:r=48000:d={seconds}",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            str(path),
        ],
        stdin=sp.PIPE,
    )
    return mux


def _fill_blocks(src, blocks):
    pixels = np.frombuffer(
        src.stdout.read(960 * 544 * 3 // 2), dtype=np.uint8
    )
    # No start-code emulation in studio-range sample bytes.
    assert pixels.size == 960 * 544 * 3 // 2 and pixels.min() > 3
    offset, col = 0, 2
    for n in (16, 8, 8):
        end = offset + 34 * 60 * n * n
        blocks[:, col : col + n * n] = (
            pixels[offset:end]
            .reshape(34, n, 60, n)
            .transpose(0, 2, 1, 3)
            .reshape(-1, n * n)
        )
        offset, col = end, col + n * n


def generate(path, seconds):
    start, sps, pps = _sequence_headers()
    src = _pixel_stream(seconds)
    mux = _mux(path, seconds)
    blocks = np.empty((34 * 60, 386), dtype=np.uint8)
    blocks[:, :2] = [13, 0]  # byte-aligned mb_type = 25
    for i in range(seconds * 20):
        _fill_blocks(src, blocks)
        header = (
            ue(0) + ue(2) + ue(0) + "0000" + ue(i % 2) + "00" + ue(0) + ue(1)
        )
        mux.stdin.write(
            sps + pps + start + bytes([101]) + pack(header + ue(25))
        )
        mux.stdin.write(blocks[0, 2:])
        mux.stdin.write(blocks[1:])
        mux.stdin.write(b"\x80")
    mux.stdin.close()
    assert src.wait() == mux.wait() == 0


if __name__ == "__main__":
    movie = Path(sys.argv[1])
    if movie.exists():
        sys.exit("Choose an unused output file")
    generate(movie, 274)
    info = movie.stat()
    print(info.st_size, "bytes")
    assert info.st_size > 2**32
    if hasattr(info, "st_blocks"):
        print(info.st_blocks * 512, "allocated bytes")
        assert info.st_blocks * 512 >= info.st_size
