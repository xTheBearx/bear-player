# Checking the WMA Voice coefficients

The WMA Voice decoder in [wmavoice.rs](../src/wmavoice.rs) includes three
generated coefficient banks. They are measurements from synthetic signals.
The implementation and the measurement programs are checked as source.
Keep the output apart so the wide rows still line up with the samples and
the tables can be compared directly to fresh output.

| Output in `src/generated/` | Generator in `tests/` | Contents |
|---|---|---|
| [wmavoice_tables.rs](../src/generated/wmavoice_tables.rs) | [voice_calibration.py](../tests/voice_calibration.py) | Spectra, gains, comfort noise and fixed excitation |
| [wmavoice_adaptive.rs](../src/generated/wmavoice_adaptive.rs) | [voice_adaptive_calibration.py](../tests/voice_adaptive_calibration.py) | Adaptive pulse gains and phase filters |
| [wmavoice_residual.rs](../src/generated/wmavoice_residual.rs) | [voice_residual_calibration.py](../tests/voice_residual_calibration.py) | Joint spectral corrections for both filter orders |

## Routine regression

Run `cargo test --locked --lib wma`. The test
`calibrated_tables_are_unchanged` compares each included table with its
reviewed SHA-256 digest, normalizing Windows line endings. It needs no
reference decoder or scientific Python packages. An unexpected change
fails even if the resulting Rust still builds.

## Reproduce the measurements

Install NumPy and SciPy and put FFmpeg on the search path. Use one BLAS
thread to reduce platform-dependent variation. In a POSIX shell, run
the following commands from the repository root.

```sh
export OPENBLAS_NUM_THREADS=1
python3 tests/voice_calibration.py --check
python3 tests/voice_adaptive_calibration.py --check
python3 tests/voice_residual_calibration.py --check
```

On PowerShell set `$env:OPENBLAS_NUM_THREADS = "1"` before running the Python
commands. Each check regenerates its arrays in memory and rejects different
names, dimensions, nonfinite estimates or discrepancies beyond rounding
tolerance. The main and adaptive checks use an absolute tolerance of
2 × 10⁻¹⁰ and a relative tolerance of 2 × 10⁻⁹. The residual fit prints
one fewer significant digit and includes subtraction of nearby estimates.
It uses 5 × 10⁻¹⁰ absolute and 2 × 10⁻⁸ relative tolerance. It also checks
the fit on held-out synthetic data. See the
[decoder notes](../DECODERS.md#numerical-data-and-references).

For a deliberate recalibration, omit `--check` and redirect output to a
temporary file. Compare the changes before replacing the corresponding
bank. Recompute the residual bank after changing either spectral codebook.
Repeat the three checks and the FFmpeg comparisons in `tests/codecs.py`.
Update the reviewed digests in [the regression](../src/wmavoice/tests.rs)
only after explaining and verifying the coefficient changes. Revisit this
workflow if the generation method or the emitted precision changes.
