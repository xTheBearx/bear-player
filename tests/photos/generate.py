"""Rebuild the synthetic photo fixtures with Pillow, pillow-heif and FFmpeg."""

import io
from pathlib import Path
from struct import pack
import subprocess
import tempfile
import textwrap
import zlib

from PIL import Image
import pillow_heif

ROOT = Path(__file__).resolve().parent
DEEP = [
    (0x0101, 0x2233, 0x4455, 0x8080),
    (0x0102, 0x2234, 0x4456, 0xFFFF),
    (0xFFFF, 0x0000, 0x8000, 0xFFFF),
    (0xABCD, 0xFEDC, 0x1234, 0x4000),
]


def save(name, data):
    lines = textwrap.wrap(data.hex(), width=64)
    (ROOT / (name + ".hex")).write_text("\n".join(lines) + "\n", "ascii")


def encode(image, kind, **options):
    buf = io.BytesIO()
    image.save(buf, format=kind, **options)
    return buf.getvalue()


def swatches():
    first = Image.frombytes(
        "RGBA", (4, 2), bytes.fromhex(
            "ff0000ff 00ff0080 0000ff40 00000000 "
            "ffff00ff 00ffffff ff00ffff 80808080"
        )
    )
    save("still.webp", encode(first, "WEBP", lossless=True))
    second = first.copy()
    second.putpixel((0, 0), (0, 0, 255, 255))
    second.putpixel((3, 0), (255, 255, 255, 255))
    opts = dict(save_all=True, append_images=[second], duration=[120, 310])
    save("motion.webp", encode(first, "WEBP", lossless=True, **opts))
    save("motion.apng", encode(first, "PNG", **opts))
    save("still.tga", encode(first, "TGA", compression="tga_rle"))


def ffmpeg(name, pixels, origin, *options):
    fmt, size = origin
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder) / name
        cmd = [
            "ffmpeg", "-loglevel", "error", "-f", "rawvideo",
            "-pix_fmt", fmt, "-s", size, "-color_range", "pc",
            "-i", "-", "-frames:v", "1",
            "-threads", "1", *options, out,
        ]
        subprocess.run(cmd, input=pixels, check=True)
        save(name, out.read_bytes())


def bars():
    gray = bytes([32] * 32 + [224] * 32) * 32
    image = Image.frombytes("L", (64, 32), gray).convert("RGB")
    save("bars.webp", encode(image, "WEBP", quality=95))
    pillow_heif.register_heif_opener()
    save("bars.heic", encode(image, "HEIF", quality=95))
    # Neutral 10-bit chroma and two levels of full-range luma.
    y = (pack("<H", 128) * 32 + pack("<H", 896) * 32) * 32
    uv = pack("<H", 512) * 1024
    ffmpeg(
        "bars.avif", y + uv, ("yuv420p10le", "64x32"),
        "-c:v", "libaom-av1", "-still-picture", "1",
        "-color_range", "pc", "-crf", "0",
    )


def chunk(kind, payload):
    check = zlib.crc32(kind + payload)
    return pack(">I", len(payload)) + kind + payload + pack(">I", check)


def blend():
    def control(seq, x, dispose, over):
        width = 2 if seq == 0 else 1
        raw = pack(">5I2H2B", seq, width, 1, x, 0, 1, 10, dispose, over)
        return chunk(b"fcTL", raw)

    def scanline(samples):
        return zlib.compress(b"\0" + bytes.fromhex(samples))

    header = pack(">2I5B", 2, 1, 16, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
    png += chunk(b"acTL", pack(">2I", 3, 0)) + control(0, 0, 0, 0)
    png += chunk(b"IDAT", scanline("ffff00000000ffff 0000ffff0000ffff"))
    png += control(1, 0, 2, 1)
    png += chunk(b"fdAT", pack(">I", 2) + scanline("00000000ffff8000"))
    png += control(3, 1, 0, 0)
    png += chunk(b"fdAT", pack(">I", 4) + scanline("ffffffffffffffff"))
    save("blend.apng", png + chunk(b"IEND", b""))


def deep():
    raw = b"".join(pack(">4H", *rgba) for rgba in DEEP)
    header = pack(">2I5B", 2, 2, 16, 6, 0, 0, 0)
    rows = b"\0" + raw[:16] + b"\0" + raw[16:]
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
    png += chunk(b"IDAT", zlib.compress(rows))
    save("deep.png", png + chunk(b"IEND", b""))
    raw = b"".join(pack("<4H", *rgba) for rgba in DEEP)
    ffmpeg("deep.tiff", raw, ("rgba64le", "2x2"), "-compression_algo", "lzw")
    ffmpeg("deep.jxl", raw, ("rgba64le", "2x2"), "-distance", "0")


def icon():
    sizes = [(8, (255, 0, 0, 255)), (16, (0, 255, 0, 128))]
    header = pack("<HHH", 0, 1, len(sizes))
    offset = len(header) + 16 * len(sizes)
    pixels = b""
    for n, color in sizes:
        png = encode(Image.new("RGBA", (n, n), color), "PNG")
        header += pack("<4B2H2I", n, n, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
        pixels += png
    save("sizes.ico", header + pixels)


def transparent_gif():
    first = Image.new("P", (3, 1), 0)
    first.putpalette([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255])
    first.putpixel((0, 0), 1)
    second = first.copy()
    second.putpixel((0, 0), 0)
    second.putpixel((2, 0), 2)
    third = first.copy()
    third.putpixel((1, 0), 3)
    data = encode(
        first, "GIF", save_all=True, append_images=[second, third],
        transparency=0, duration=[100, 180, 300], disposal=[2, 3, 1],
        optimize=False,
    )
    save("clear.gif", data)


def rotated():
    image = Image.new("RGB", (32, 16), (255, 0, 0))
    image.paste((0, 255, 0), (16, 0, 32, 8))
    image.paste((0, 0, 255), (0, 8, 16, 16))
    image.paste((255, 255, 255), (16, 8, 32, 16))
    exif = Image.Exif()
    exif[274] = 6
    save("right.jpg", encode(image, "JPEG", exif=exif, quality=98))


if __name__ == "__main__":
    swatches()
    bars()
    blend()
    deep()
    icon()
    rotated()
    transparent_gif()
