"""Fit WMA Voice adaptive gain and phase tables from synthetic pulses.

Use OPENBLAS_NUM_THREADS=1 with NumPy, SciPy and FFmpeg. Pass --check to
verify the adaptive coefficients. FFmpeg is solely a measurement oracle.
"""
from voice_calibration import run_calibration, np, ss, sl, pcm, pack, sp, lags


def pulse_frame(mode, pitch, gains):
    # All five pulses occupy the first five positions. Pitch 200 uses a
    # 92-sample lag so the delayed signal is known throughout the block.
    bits = "11"*(mode//3) + f"{mode%3:02b}"
    for i, gain in enumerate(gains):
        bits += "10000" if i else f"{pitch:08b}"
        bits += ("10000" if mode == 8 else "100")*5 + f"{gain:07b}"
    return bits


def inverse():
    pairs = ([20, 87]*6, [32]*12)
    x, y = [pcm([code]*2, fixed=pairs) for code in (0x555555, 0)]
    a, b = lags(x[160:], 10), lags(y[160:], 10)
    mat = np.column_stack((a[:, 1:], -b[:, 1:]))
    coeff = np.linalg.lstsq(mat, b[:, 0]-a[:, 0], rcond=None)[0]
    return np.r_[1, coeff[:10]]


def excitation(frames, stride=100):
    ext = bytearray(46)
    groups = "".join(f"{i//3:03b}" for i in range(17))
    ext[22:29] = int(groups.ljust(56, "0"), 2).to_bytes(7, "big")
    fmt = pack("<HHIIHHH", 10, 1, 8000, 1000, stride, 16, 46) + ext
    data = bytearray()
    for i in range(len(frames)//3):
        bits = f"{i%16:04b}0000001" + "0"*(8*stride-1).bit_length() + "10"
        for frame in frames[3*i:3*i+3]:
            bits += f"{0x555555:024b}" + frame
        data += int(bits.ljust(stride*8, "0"), 2).to_bytes(stride, "big")
    body = (
        b"WAVEfmt "
        + pack("<I", len(fmt))
        + fmt
        + b"data"
        + pack("<I", len(data))
        + data
    )
    wav = b"RIFF" + pack("<I", len(body)) + body
    raw = sp.check_output(
        "ffmpeg -v error -xerror -i - -f f32le -".split(), input=wav
    )
    audio = np.frombuffer(raw, "<f4").astype(float)
    assert len(audio) == len(frames)*160
    return np.convolve(audio, inverse())[:len(audio)]


def train(mode, count):
    gains = np.random.default_rng(435).integers(128, size=count)
    blocks = 2 if mode == 8 else 8
    size = 160//blocks
    e = excitation(
        [
            pulse_frame(mode, 200, gains[i : i + blocks])
            for i in range(0, count, blocks)
        ]
    )
    return (
        gains,
        e.reshape(-1, size),
        np.r_[np.zeros(92), e[:-92]].reshape(-1, size),
    )


def adaptive_gain():
    g, z, p = train(8, 6000)
    # Outside pulse positions the excitation contains only scaled history.
    z, p = z[5:, 5:], p[5:, 5:]
    ratios = np.sum(z*p, axis=1)/np.sum(p*p, axis=1)
    return np.array([np.median(ratios[g[5:] == j]) for j in range(128)]).round(
        2
    )


def factors(a, pulse):
    g, z, p = train(14, 12000)
    f = np.mean((z-a[g, None]*p)[:, :5], 1)
    idx = np.arange(10, len(g))
    cols = g[idx[:, None]-np.arange(9)] + 128*np.arange(9)
    x = ss.csr_matrix((np.ones(cols.size), (np.repeat(np.arange(len(idx)), 9),
                       cols.flatten())), shape=(len(idx), 128*9))
    y = np.log(f[idx])
    valid = np.isfinite(y)
    for threshold in [.005, .0001, .00002, .000005]:
        c = sl.lsqr(x[valid], y[valid], atol=1e-12, btol=1e-12)[0]
        valid &= abs(y-x@c) < threshold
    assert valid.sum() > 11000
    m = c.reshape(-1, 128)
    # The six significant lag rows share a single gain-dependent vector.
    u = m[1:]-m[1:].mean(1)[:, None]
    weights = (u@u[0]/(u[0]@u[0]))[:6]
    base = m[0]+m[1:].mean(1).sum()
    initial = np.log(pulse)-base[40]
    return np.exp(base+initial), u[0]-initial/weights.sum(), weights


def phases(a):
    fixed = "01"+f"{20:08b}{32:06b}{87:08b}{32:06b}"
    pitches = [200, 81, 82, 83, 1, 2, 3, 121, 177]
    e = excitation(
        [
            z
            for p in pitches
            for z in [fixed, fixed, pulse_frame(8, p, [40, 40])]
        ],
        140,
    )
    level = np.mean(e[320:325]-a[40]*e[228:233])
    taps = []
    for i, pitch in enumerate(pitches[1:], 1):
        start = i*480+320
        block = e[start:start+80].copy()
        lag = int(20+pitch/4 if pitch < 120 else 50+(pitch-120)/2)
        block[:5] -= level
        block /= a[40]
        mat = np.lib.stride_tricks.sliding_window_view(
            np.r_[e[start - lag - 8 : start], block], 16
        )[:80]
        if i <= 3:
            taps.append(
                np.linalg.lstsq(mat[: lag - 7], block[: lag - 7], rcond=None)[0]
            )
        phase = pitch%4-1 if pitch < 120 else 1
        assert np.max(abs(mat@taps[phase]-block)) < 1e-6
    return level, np.array(taps)


def emit(a, model, taps):
    amp, hist, w = model
    print(
        "// Estimated on synthetic speech by "
        "tests/voice_adaptive_calibration.py"
    )
    for name, values in [
        ("PITCH_GAIN", a),
        ("PULSE_GAIN", amp),
        ("GAIN_HISTORY", hist),
        ("GAIN_WEIGHTS", w),
        ("PHASE", taps.flatten()),
    ]:
        print(f"#[rustfmt::skip]\nconst {name}: [f64; {len(values)}] = [")
        for i in range(0, len(values), 8):
            print("    " + ", ".join(f"{v:.10e}" for v in values[i:i+8]) + ",")
        print("];")


def asymmetric(gain, amp, history, weights):
    # A transition from 100 to 110 samples advances by one eighth of
    # a sample every two output samples. Fit each phase separately.
    rng = np.random.default_rng(54)
    frames = []
    for _ in range(160):
        frames.append(
            "01" + "".join(f"{rng.integers(256):08b}{32:06b}" for _ in range(2))
        )
        for pitch in (100, 110):
            pulses = "100000000"*2 + "10000"*3
            frames.append("1100" + f"{pitch-20:07b}" + (pulses+f"{40:07b}")*2)
    e = excitation(frames, 140).reshape(-1, 480)
    signal = e[:, 320:400].copy()
    level = amp[40]*np.exp(history[40]*sum(weights))
    signal[:, :5] -= level
    signal[:, :2] -= level
    signal /= gain[40]
    taps = []
    for phase in range(8):
        windows, outputs = [], []
        for i in range(2*phase+1, 80, 16):
            start = 320+i-100-i//16-(phase > 4)-8
            windows.append(e[:, start:start+17])
            outputs.append(signal[:, i])
        mat, target = np.vstack(windows), np.concatenate(outputs)
        c = np.linalg.lstsq(mat, target, rcond=None)[0]
        assert np.std(mat@c-target) < 1e-7
        taps.append(c)
    return taps


def emit_asymmetric(taps):
    print("#[rustfmt::skip]\nconst ASYMMETRIC: [[f64; 17]; 8] = [")
    for row in taps:
        print("    [" + ", ".join(f"{v:.10e}" for v in row) + "],")
    print("];")


def generate():
    gain = adaptive_gain()
    first, phase = phases(gain)
    model = factors(gain, first)
    emit(gain, model, phase)
    emit_asymmetric(asymmetric(gain, *model))


if __name__ == "__main__":
    run_calibration(__doc__, generate, "adaptive")
