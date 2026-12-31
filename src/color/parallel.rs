//! Process independent output rows without nesting decoder thread pools.

use super::rows::best;

/// Small planes and the inside of an existing decoder job stay serial.
pub(crate) fn workers(pixels: usize) -> usize {
    if pixels < 1 << 21 {
        1
    } else {
        crate::pool::threads().min(4)
    }
}

/// The caller handles the first band. No shared output and no copy at
/// handoff. If the OS declines a worker, finish sequentially after joins.
pub(crate) fn bands(
    out: &mut [u8],
    pitch: usize,
    workers: usize,
    work: impl Fn(usize, &mut [u8]) + Sync,
) {
    let lines = out.len() / pitch;
    if workers < 2 || lines < 2 {
        return work(0, out);
    }
    let rows = lines.div_ceil(workers);
    let complete = std::thread::scope(|scope| {
        let work = &work;
        let mut pieces = out.chunks_mut(rows * pitch);
        let first = pieces.next().unwrap();
        for (index, part) in pieces.enumerate() {
            let run = move || work((index + 1) * rows, part);
            let thread = std::thread::Builder::new();
            if thread.spawn_scoped(scope, run).is_err() {
                return false;
            }
        }
        work(0, first);
        true
    });
    if !complete {
        work(0, out);
    }
}

pub(super) fn rgb(data: &[u8], w: usize, h: usize, jobs: usize) -> Vec<u8> {
    let stride = w.div_ceil(2);
    let (y, chroma) = data.split_at(w * h);
    let (u, v) = chroma.split_at(stride * h.div_ceil(2));
    let mut out = vec![0; w * h * 3];
    let row = best();
    bands(&mut out, w * 3, jobs, |first, dest| {
        for (i, pixels) in dest.chunks_exact_mut(w * 3).enumerate() {
            let line = first + i;
            let off = (line / 2) * stride;
            // SAFETY: best() checked ISA support, all slices are bounded.
            unsafe {
                row(
                    &y[line * w..][..w],
                    &u[off..][..stride],
                    &v[off..][..stride],
                    pixels,
                )
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(w: usize, h: usize) -> Vec<u8> {
        let n = crate::color::Chroma::C420.samples(w, h);
        (0..n).map(|i| (i.wrapping_mul(113) >> 4) as u8).collect()
    }

    #[test]
    fn chroma_phase_is_absolute_at_odd_band_boundaries() {
        for (w, h) in [(1, 1), (29, 13), (128, 9), (525, 91)] {
            let data = fixture(w, h);
            let expected = rgb(&data, w, h, 1);
            for jobs in [2, 3, 4] {
                assert_eq!(rgb(&data, w, h, jobs), expected);
            }
        }
    }

    #[test]
    fn four_k_matches_a_single_worker() {
        let (w, h) = (3840, 2160);
        let data = fixture(w, h);
        let serial = rgb(&data, w, h, 1);
        assert!(rgb(&data, w, h, 4) == serial);
        assert_eq!(workers((1 << 21) - 1), 1);
        assert!((1..=4).contains(&workers(w * h)));
    }

    #[test]
    #[ignore = "measure release-mode 4K CPU output without device pacing"]
    fn measure_4k() {
        let (w, h) = (3840, 2160);
        let input = fixture(w, h);
        for jobs in [1, 4] {
            let mut samples = Vec::new();
            for _ in 0..25 {
                let start = std::time::Instant::now();
                let frame = rgb(&input, w, h, jobs);
                std::hint::black_box(&frame);
                samples.push(start.elapsed());
            }
            samples.sort_unstable();
            println!("{jobs} workers, 4K BT.601 median {:?}", samples[12]);
        }
    }
}
