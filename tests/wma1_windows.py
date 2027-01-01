"""Diagnose WMA1 window boundaries after building the release pcm example.

Use the same six unit coefficients in each block. Only the number of zero
exponent deltas between the initial exponent and the coefficients changes.
This is a diagnostic for reference decoder differences, not an encoder.
"""
from array import array
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory


def stream(template, shift, deltas, fixed=False):
    wave = bytearray(template)
    start = wave.index(b"data") + 8
    stride = int.from_bytes(wave[32:34], "little")
    wave[40] = 1 if fixed else (13 if shift == 4 else 5)
    size = "" if fixed else format(shift, "03b" if shift == 4 else "02b")
    # Coded mono, gain 60, fresh short envelope, initial exponent 20.
    block = size + "10111011" + ("1" if shift else "") + "01010"
    block += "0" * deltas + "000" * 6 + "011110"
    frames = bytearray()
    for i in range(10):
        packet = (size * 2 if i == 0 else "") + block * (1 << shift)
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    wave[start:] = frames
    wave[start - 4:start] = len(frames).to_bytes(4, "little")
    wave[4:8] = (len(wave) - 8).to_bytes(4, "little")
    return wave


def _reference(name, mono):
    ref = run(
        ["ffmpeg", "-v", "error", "-i", name, "-f", "f32le", "-"],
        capture_output=True,
    )
    if ref.returncode or len(ref.stdout) != 4 * len(mono) or ref.stderr:
        return None
    return array("f", ref.stdout)


def compare(root, template, shift, fixed=False):
    name = root / "window.wav"
    grid = 21 if shift == 4 else 24
    name.write_bytes(stream(template, shift, grid, fixed))
    player = Path("target/release/examples/pcm")
    result = run([player, name], check=True, capture_output=True)
    mono = array("f", result.stdout)[::2]
    assert len(mono) == 9 * 2048 and max(mono) > 0.001
    label = "fixed" if fixed else f"{2048 >> shift} samples"
    matches = []
    # Try the frequency grid first and the independently measured 7.1.6
    # positions second. Report rejected and mismatching streams separately.
    for count in ([grid] if fixed else [grid, 126 - 25 * shift]):
        name.write_bytes(stream(template, shift, count, fixed))
        ref = _reference(name, mono)
        if ref is None:
            print(label, count, "deltas rejected or incomplete")
            continue
        error = max(abs(a - b) for a, b in zip(mono, ref))
        print(label, count, "deltas, peak error", error)
        if error < 1e-7:
            matches.append(count)
    assert matches, f"No reference layout matched {label}"


def main():
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        source = root / "base.wav"
        run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
             "anullsrc=r=44100:cl=mono:d=0.3", "-c:a", "wmav1", "-b:a",
             "128k", source], check=True)
        template = source.read_bytes()
        compare(root, template, 0, fixed=True)
        for shift in range(5):
            compare(root, template, shift)


if __name__ == "__main__":
    main()
