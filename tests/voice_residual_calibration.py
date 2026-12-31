"""Optional WMA Voice joint spectral calibration, using synthetic WAVs.

Requires the dependencies of voice_calibration.py. Run with
OPENBLAS_NUM_THREADS=1 and --check to verify the residual coefficients.
No stored reference audio or third-party decoder code is used.
"""
import sys

from voice_calibration import (
    GENERATED, Tolerances, lags, np, pcm, residual_pcm, run_calibration, sl, ss,
)


def _fixed_excitation():
    # Repeat the same two position/gain pairs so the unknown excitation
    # cancels between two independently coded stationary filters.
    pairs = ([20, 87]*6, [32]*12)
    x, y = [pcm([code]*2, fixed=pairs) for code in (0x555555, 0)]
    a, b = lags(x[160:], 10), lags(y[160:], 10)
    mat = np.column_stack((a[:, 1:], -b[:, 1:]))
    coeff = np.linalg.lstsq(mat, b[:, 0]-a[:, 0], rcond=None)[0]
    excitation = np.convolve(x, np.r_[1, coeff[:10]])[480:640]
    return excitation


def probe(values, flags):
    excitation = _fixed_excitation()
    pairs = ([20, 87]*(len(values)*3), [32]*(len(values)*6))
    audio = residual_pcm(values, flags, pairs)
    order = 16 if flags & 4096 else 10
    blocks = lags(np.r_[np.zeros(order), audio], order).reshape(-1, 80, order+1)
    rhs = np.tile(excitation, len(audio)//160).reshape(-1, 80)-blocks[:, :, 0]

    def roots(poly):
        # Eigenvalues of the companion matrices are polynomial roots.
        matrix = np.zeros((len(poly), order+1, order+1))
        matrix[:, 0, :] = -poly[:, 1:]
        matrix[:, 1:, :-1] = np.eye(order)
        return np.angle(np.linalg.eigvals(matrix))

    estimates = []
    for start in range(0, len(blocks), 512):
        m = blocks[start:start+512, :, 1:].copy()
        t = m.transpose(0, 2, 1)
        c = np.linalg.solve(t@m, t@rhs[start:start+512, :, None])[:, :, 0]
        poly = np.column_stack([np.ones(len(c)), c, np.zeros(len(c))])
        angles = np.column_stack(
            [roots(poly + poly[:, ::-1]), roots(poly - poly[:, ::-1])]
        )
        estimates.append(np.sort(angles, axis=1)[:, order+1:-1])
    # Undo the quarter and three-quarter interpolation inside the frame.
    block = np.concatenate(estimates).reshape(-1, 3, 2, order)
    return 1.5*block[:, :, 1]-.5*block[:, :, 0]


def fixture(wide):
    # Use well-spaced anchors to isolate residuals from gap enforcement.
    rng = np.random.default_rng(3421)
    v = rng.integers(1 << (34 if wide else 24), size=20000)
    path = GENERATED / "wmavoice_tables.rs"
    marker = "static WIDE:" if wide else "static BOOK:"
    body = path.read_text().split(marker)[1].split(" = [")[1].split("];")[0]
    table = np.array([np.fromstring(line.strip()[1:-2], sep=",")
                      for line in body.splitlines() if line.strip()])
    if wide:
        a = (
            table[v >> 26]
            + table[256 + (v >> 20 & 63)]
            + table[320 + (v >> 13 & 127)]
            + table[448 + (v >> 7 & 63)]
            + table[512 + (v & 127)]
        )
    else:
        a = (
            table[v >> 16]
            + table[256 + (v >> 10 & 63)]
            + table[320 + (v >> 5 & 31)]
            + table[352 + (v & 31)]
        )
    anchors = rng.choice(v[np.diff(a).min(1) > .085], 7200)
    width = 26 if wide else 24
    return (anchors << width) + rng.integers(1 << width, size=len(anchors))


def _residual_matrix(values, wide):
    v = values[1:]
    selector = (v >> (21 if wide else 19)) & 31
    if wide:
        cols = [v & 127, 128+(v >> 7 & 127), 256+(v >> 14 & 127)]
    else:
        cols = [v & 63, 64+(v >> 6 & 63), 128+(v >> 12 & 127)]
    mat = ss.csr_matrix(
        (
            np.ones(len(v) * 3),
            (np.repeat(np.arange(len(v)), 3), np.stack(cols, axis=1).flatten()),
        ),
        shape=(len(v), 384 if wide else 256),
    )
    return v, selector, mat


def _estimate(obs, k, x, target):
    # Trim ill-conditioned inversions and constrained spectral gaps.
    valid = (
        (np.arange(len(obs)) < len(obs) - 500)
        & (obs[:, k] > 0.00475)
        & (obs[:, k] < 3.1368)
    )
    if k:
        valid &= obs[:, k]-obs[:, k-1] > .03929
    for threshold in [.25, .05, .01, .002, .0001, .00002]:
        c = sl.lsqr(x[valid], target[valid], atol=1e-10, btol=1e-10)[0]
        valid &= abs(x@c-target) < threshold
    return c


def fit(flags):
    wide = flags & 4096
    values = fixture(wide)
    p = probe(values, flags)
    v, selector, mat = _residual_matrix(values, wide)
    pred = np.zeros_like(p[1:, :2])
    tables = []
    for j in range(2):
        obs = p[1:, j, :]
        for k in range(p.shape[-1]):
            target = obs[:, k]-p[1:, 2, k]
            diff = p[:-1, 2, k]-p[1:, 2, k]
            interp = ss.csr_matrix(
                (diff, (np.arange(len(v)), selector)), shape=(len(v), 32)
            )
            x = ss.hstack([mat, interp]).tocsr()
            c = _estimate(obs, k, x, target)
            tables.append(c)
            low = np.pi*.0015 if k == 0 else pred[:, j, k-1]+np.pi/80
            pred[:, j, k] = np.clip(x@c+p[1:, 2, k], low, np.pi*.9985)
    err = abs(pred[-500:]-p[-500:, :2]).max((1, 2))
    print(
        flags,
        "held-out 95th percentile and max",
        np.quantile(err, [0.95, 1]),
        file=sys.stderr,
    )
    assert np.quantile(err, .95) < .00001
    return np.array(tables).T


def emit(a,b):
    n=a.shape[1]//2
    co=np.vstack(((a[:-32]+b[:-32])/2,a[-32:],b[-32:]))
    print(
        f"#[rustfmt::skip]\nstatic RESIDUAL{n}: [[f64; {2 * n}]; {len(co)}] = ["
    )
    for r in co:
        print("    ["+", ".join(f"{v:.8e}" for v in r)+"],")
    print("];")


def generate():
    for mode in (0, 4096):
        emit(fit(mode), fit(mode+8192))


if __name__ == "__main__":
    run_calibration(__doc__, generate, "residual", Tolerances(2e-8, 5e-10))
