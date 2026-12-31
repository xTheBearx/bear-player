"""Optional calibration for the WMA Voice noise and fixed speech models.

Requires FFmpeg on PATH, NumPy and SciPy. Run with OPENBLAS_NUM_THREADS=1
and redirect stdout to a temporary file to inspect the Rust tables.
Pass --comfort-only to regenerate just the comfort noise table.
Pass --check to compare the estimates with the decoder tables.
The oracle only sees synthetic WAVs. Two filters driven by the same
excitation let us solve for both sets of LPC coefficients by eliminating
that unknown input. Invert one filter to measure subsequent probes.
"""
import argparse
import ast
import contextlib
import io
from pathlib import Path
import re
import sys
from typing import NamedTuple
from struct import pack
import subprocess as sp

import numpy as np
import scipy.sparse as ss
import scipy.sparse.linalg as sl
from scipy.spatial import cKDTree


def _format(flags):
    groups = "".join(f"{i//3:03b}" for i in range(17))
    ext = bytearray(46)
    ext[18:22] = pack("<I", flags)
    ext[22:29] = int(groups.ljust(56, "0"), 2).to_bytes(7, "big")
    return pack("<HHIIHHH", 10, 1, 8000, 1000, 60, 16, len(ext)) + ext


def _fixed_pair(fixed, first):
    return "".join(
        f"{fixed[0][k]:08b}{fixed[1][k]:06b}" for k in (first, first + 1)
    )


def _packets(values, flags, excitation, residual):
    gains, fixed = excitation
    data = bytearray()
    for i, index in enumerate(values):
        bits = f"{i%16:04b}{int(residual)}000001" + "0"*9 + "10"
        if residual:
            bits += format(index, "060b" if flags & 4096 else "048b")
        for j in range(3):
            gain = gains[i*3+j] if gains is not None else 100
            width = 34 if flags & 4096 else 24
            if fixed is None:
                bits += f"{index:0{width}b}00{gain:08b}"
            else:
                bits += "01" if residual else f"{index:0{width}b}01"
                first = i*6+j*2
                bits += _fixed_pair(fixed, first)
        data += int(bits.ljust(480, "0"), 2).to_bytes(60, "big")
    return data


def pcm(values, gains=None, flags=0, fixed=None):
    data = _packets(values, flags, (gains, fixed), False)
    return _decode(values, _format(flags), data)


def residual_pcm(values, flags, fixed):
    data = _packets(values, flags, (None, fixed), True)
    return _decode(values, _format(flags), data)


def _decode(values, fmt, data):
    body = (
        b"WAVEfmt "
        + pack("<I", len(fmt))
        + fmt
        + b"data"
        + pack("<I", len(data))
        + data
    )
    wav = b"RIFF" + pack("<I", len(body)) + body
    output = sp.check_output(
        "ffmpeg -v error -xerror -i - -f f32le -".split(), input=wav
    )
    assert len(output) == len(values)*480*4
    return np.frombuffer(output, "<f4").astype(float)


def lags(samples, order):
    return np.lib.stride_tricks.sliding_window_view(samples, order+1)[:, ::-1]


def solve_filters(x, y):
    # Reduce the augmented least-squares system a chunk at a time. QR
    # preserves the residual norm for every candidate filter pair, so
    # only the small triangular factor needs to survive between chunks.
    # Avoid forming the normal equations for closely spaced LPC poles.
    reduced = np.empty((0, 2*x.shape[1]-1))
    for start in range(0, len(x), 32768):
        a, b = x[start:start+32768], y[start:start+32768]
        rows = np.column_stack((a[:, 1:], -b[:, 1:], b[:, 0]-a[:, 0]))
        reduced = np.linalg.qr(np.vstack((reduced, rows)), mode="r")
    cutoff = np.finfo(float).eps * max(len(x), reduced.shape[1]-1)
    return np.linalg.lstsq(reduced[:, :-1], reduced[:, -1], rcond=cutoff)[0]


def excitation(n, flags=0):
    a = pcm([0]*n, flags=flags)
    b = pcm([0x555555]*n, flags=flags)
    order = 16 if flags & 4096 else 10
    x, y = lags(a[160:], order), lags(b[160:], order)
    coeff = solve_filters(x, y)
    return np.r_[1, coeff[order:]], b


def infer(values, flags=0):
    coeff, b = excitation(len(values), flags)
    e = np.convolve(b, coeff)[:len(b)]
    data = pcm(values, flags=flags)
    order = len(coeff)-1
    out = []
    for i in range(len(values)):
        # The first frame interpolates from the preceding filter.
        p = i*480 + 180
        mat = lags(data[p-order:p+290], order)
        c = np.linalg.lstsq(mat[:, 1:], e[p:p+290]-mat[:, 0], rcond=None)[0]
        a = np.r_[1., c, 0.]
        roots = np.r_[np.roots(a+a[::-1]), np.roots(a-a[::-1])]
        out.append(np.sort(np.angle(roots))[order+1:-1])
    return np.array(out)


def _spectral_matrix(v, wide, size):
    if wide:
        cols = [v >> 26, 256+((v >> 20)&63), 320+((v >> 13)&127),
                448+((v >> 7)&63), 512+(v&127)]
    else:
        cols = [v >> 16, 256+((v >> 10)&63), 320+((v >> 5)&31), 352+(v&31)]
    design = ss.csr_matrix(
        (
            np.ones(len(v) * len(cols)),
            (
                np.repeat(np.arange(len(v)), len(cols)),
                np.stack(cols, axis=1).flatten(),
            ),
        ),
        shape=(len(v), size),
    )
    return design


def _spectral_book(order, wide, obs, design):
    book = []
    for j in range(order):
        # Exclude enforced minimum gaps and reserve 1000 indices for validation.
        valid = np.arange(len(obs)) < len(obs)-1000
        if j > 0:
            valid &= obs[:, j]-obs[:, j-1] > np.pi/80+1e-5
        if wide and j == 0:
            valid &= obs[:, 0] > np.pi*.0015+1e-4
        if not wide and j < 9:
            valid &= obs[:, j+1]-obs[:, j] > np.pi/80+1e-5
        for threshold in [0.002, 0.0002, 0.00005]:
            c = sl.lsqr(design[valid], obs[valid, j], atol=1e-10, btol=1e-10)[0]
            valid &= abs(obs[:, j]-design@c) < threshold
        book.append(c)
    book = np.stack(book).T
    return book


def spectral(wide):
    order, width, size, flags = (
        (16, 34, 640, 4096) if wide else (10, 24, 384, 0)
    )
    v = np.random.default_rng(9876).integers(0, 1 << width, 12000)
    obs = infer(v, flags)
    design = _spectral_matrix(v, wide, size)
    book = _spectral_book(order, wide, obs, design)
    pred = design@book
    n = 256 if wide else 120
    shift = np.median(infer(v[:n], flags | 16384)-pred[:n], axis=0)
    for j in range(order):
        lower = np.pi*.0015 if j == 0 else pred[:, j-1]+np.pi/80
        pred[:, j] = np.clip(pred[:, j], lower, np.pi*(.9985-(order-1-j)/80))
    error = abs(pred[-1000:]-obs[-1000:]).max()
    print("Held-out maximum angle error", error, file=sys.stderr)
    assert error < 1e-5

    return book, shift


def _window_positions(frames):
    tree = cKDTree(frames[:, :6])
    representatives = {
        min(xs) for xs in tree.query_ball_point(frames[:, :6], 1e-4)
    }
    assert len(representatives) == 840
    following = {}
    for i in representatives:
        candidates = tree.query_ball_point(frames[i, 1:7], 1e-4)
        if candidates:
            following[i] = min(candidates)
    start, = representatives.difference(following.values())
    positions = np.full(len(frames), -1)
    for offset in range(840):
        positions[tree.query_ball_point(frames[start, :6], 1e-4)] = offset
        start = following.get(start)
    assert start is None and positions.min() == 0
    return positions


def fit():
    coeff, _ = excitation(12)
    b = pcm([0x555555]*90)
    g = pcm([0x555555]*90, list(range(256))+[0]*14)
    e = np.convolve(b, coeff)[:len(b)]
    t = np.convolve(g, coeff)[:len(g)]
    gains = np.median((t/e).reshape(-1, 160), axis=1)[:256]*np.std(e[160:])

    # Recover the excitation codebook from overlapping 160-sample
    # windows. Six consecutive taps distinguish adjacent positions.
    # Discard the first frame while the spectral filter settles.
    coeff, b = excitation(4000)
    frames = np.convolve(b, coeff)[160:len(b)].reshape(-1, 160)
    frames /= np.std(e[160:])
    positions = _window_positions(frames)
    taps = positions[:, None] + np.arange(160)
    shape = np.bincount(taps.ravel(), frames.ravel()) / np.bincount(
        taps.ravel()
    )
    assert len(shape) == 999 and np.std(frames-shape[taps]) < 1e-5
    return gains, shape


def comfort_table(noise):
    print("#[rustfmt::skip]\nconst COMFORT: [f64; 999] = [")
    for i in range(0,999,8):
        print("    "+", ".join(f"{v:.9e}" for v in noise[i:i+8])+",")
    print("];")


def tables(narrow, excitation_model, broadband):
    co, shift = narrow
    gains, noise = excitation_model
    wide, offset = broadband

    def row(values):
        return "["+", ".join(f"{v:.9e}" for v in values)+"]"

    print(
        "// Estimated from synthetic WMA Voice probes by "
        "tests/voice_calibration.py"
    )
    print("#[rustfmt::skip]\nstatic BOOK: [[f64; 10]; 384] = [")
    for r in co:
        print("    "+row(r)+",")
    print("];")
    print("#[rustfmt::skip]\nconst SHIFT: [f64; 10] = "+row(shift)+";")
    print("#[rustfmt::skip]\nconst GAIN: [f64; 256] = [")
    for i in range(0,256,8):
        print("    "+row(gains[i:i+8])[1:-1]+",")
    print("];")
    comfort_table(noise)
    print("#[rustfmt::skip]\nstatic WIDE: [[f64; 16]; 640] = [")
    for r in wide:
        print("    "+row(r)+",")
    print("];")
    print("#[rustfmt::skip]\nconst OFFSET: [f64; 16] = "+row(offset)+";")


def fixed_tables():
    # Invert a known stationary filter, then fit the overlapping 80-tap
    # excitation windows and relative gains. No decoded audio is stored.
    coeff, _ = excitation(12)
    offsets = np.arange(1032) % 256
    def residual(indices, levels):
        data = pcm([0x555555]*(len(indices)//6), fixed=(indices, levels))
        return np.convolve(data, coeff)[:len(data)].reshape(-1, 80)[2:]
    windows = residual(offsets, np.full(len(offsets), 32))
    taps = offsets[2:, None] + np.arange(80)
    shape = np.bincount(taps.ravel(), windows.ravel()) / np.bincount(
        taps.ravel()
    )
    assert np.std(windows-shape[taps]) < 1e-7
    levels = np.arange(1032) % 64
    measured = residual(np.zeros(len(levels), dtype=int), levels)
    base = shape[:80]
    ratios = (measured@base) / (base@base)
    scales = np.array([np.median(ratios[levels[2:] == k]) for k in range(64)])
    scales[:2] = 0.0  # Both codes produce zero from a reset filter.
    assert np.std(measured - scales[levels[2:], None]*base) < 1e-6
    for name, values in [("FIXED", shape), ("SCALE", scales)]:
        print(f"#[rustfmt::skip]\nconst {name}: [f64; {len(values)}] = [")
        for i in range(0, len(values), 8):
            print("    " + ", ".join(f"{v:.9e}" for v in values[i:i+8]) + ",")
        print("];")


def generate(comfort_only):
    if comfort_only:
        comfort_table(fit()[1])
        return
    tables(spectral(False), fit(), spectral(True))
    fixed_tables()


GENERATED = Path(__file__).resolve().parents[1] / "src" / "generated"


class Tolerances(NamedTuple):
    relative: float = 2e-9
    absolute: float = 2e-10


def _parse_tables(text):
    arrays = re.findall(
        r"(?:const|static) (\w+): [^=]+ = (\[.*?\]);", text, re.S
    )
    parsed = {
        name: np.asarray(ast.literal_eval(body)) for name, body in arrays
    }
    if len(parsed) != len(arrays):
        raise ValueError("duplicate constant in WMA Voice calibration")
    return parsed


def check_tables(generated, source, comfort_only=False, limits=Tolerances()):
    actual = _parse_tables(generated)
    expected = _parse_tables(source)
    names = {"COMFORT"} if comfort_only else set(expected)
    if not names or set(actual) != names:
        raise ValueError(f"unexpected tables {set(actual) ^ names}")
    for name, values in actual.items():
        reference = expected[name]
        if values.shape != reference.shape or not np.isfinite(values).all():
            raise ValueError(f"invalid coefficients for {name}")
        # Rounding in different least-squares implementations can move
        # estimates across a last-digit boundary in the printed tables.
        np.testing.assert_allclose(
            values, reference, atol=limits.absolute, rtol=limits.relative,
            err_msg=name,
        )
        print(
            name,
            values.size,
            "maximum absolute difference",
            np.max(abs(values - reference)),
        )


def run_calibration(description, generate, table, limits=Tolerances()):
    """Print one bank or regenerate it in memory and check its coefficients."""
    parser = argparse.ArgumentParser(description=description)
    if table == "tables":
        parser.add_argument("--comfort-only", action="store_true")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    options = [args.comfort_only] if table == "tables" else []
    if not args.check:
        generate(*options)
        return
    with contextlib.redirect_stdout(io.StringIO()) as output:
        generate(*options)
    path = GENERATED / f"wmavoice_{table}.rs"
    source = path.read_text(encoding="utf-8")
    check_tables(output.getvalue(), source, *options, limits=limits)


if __name__ == "__main__":
    run_calibration(__doc__, generate, "tables")
