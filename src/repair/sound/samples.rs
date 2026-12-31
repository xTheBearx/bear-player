//! Identify the byte order, bit depth and channel count of raw PCM.
use super::Sound;

/// Plain samples. The bytes that count most vary least.
pub(super) fn samples_of(data: &[Vec<u8>]) -> Option<Sound> {
    let total: usize = data.iter().map(Vec::len).sum();
    // Whole runs hold whole samples.
    if total < 4096 {
        return None;
    }
    let runs = &data[..data.len().max(2) - 1];
    let (bits, big) = encoding(runs)?;
    let mono = is_mono(runs, bits, big);
    Some(Sound::Pcm(
        48000,
        if mono { 1 } else { 2 },
        bits,
        big,
        [0; 2],
    ))
}

fn encoding(runs: &[Vec<u8>]) -> Option<(usize, bool)> {
    let mut best = (0.2, 0, false);
    for bits in [16, 24] {
        let n = bits / 8;
        for big in [false, true] {
            let top = if big { 0 } else { n - 1 };
            let size = amplitude(runs, n, top);
            // A real sound never uses its range evenly.
            if size < best.0 * 0.8 {
                best = (size, bits, big)
            }
        }
    }
    let (_, bits, big) = best;
    if bits == 0 {
        return None;
    }
    Some((bits, big))
}

fn amplitude(runs: &[Vec<u8>], n: usize, top: usize) -> f64 {
    let (mut sum, mut count) = (0u64, 0u64);
    for b in runs {
        for s in b.chunks_exact(n) {
            sum += (s[top] as i8).unsigned_abs() as u64;
            count += 1
        }
    }
    sum as f64 / count.max(1) as f64 / 128.
}

fn is_mono(runs: &[Vec<u8>], bits: usize, big: bool) -> bool {
    // Differences to the next sample at even and odd places, and to the one
    // after it.
    let mut off = [0u64; 3];
    let n = bits / 8;
    for b in runs {
        let value = |s: &[u8]| {
            let (a, b) = if big {
                (s[0], s[1])
            } else {
                (s[n - 1], s[n - 2])
            };
            i16::from_be_bytes([a, b]) as i64
        };
        let list: Vec<i64> = b.chunks_exact(n).map(value).collect();
        for (i, w) in list.windows(3).enumerate() {
            off[i % 2] += w[0].abs_diff(w[1]);
            off[2] += w[0].abs_diff(w[2])
        }
    }
    let [even, odd, next] = off.map(|v| v as f64);
    // In one channel all neighbours are alike, in two every second one is.
    let same = even < odd * 1.1 && odd < even * 1.1;
    let half = runs.iter().filter(|b| b.len() % (2 * n) != 0).count();
    half * 4 > runs.len() || same && even + odd < next * 0.9
}

#[test]
fn plain_sound_needs_enough_evidence_and_discriminates_byte_order() {
    assert!(samples_of(&[]).is_none());
    assert!(samples_of(&[vec![0; 4095]]).is_none());
    for big in [false, true] {
        let samples = (0..4096)
            .flat_map(|n| {
                let n = (n % 2048) as i16;
                if big {
                    n.to_be_bytes()
                } else {
                    n.to_le_bytes()
                }
            })
            .collect();
        assert_eq!(encoding(&[samples]), Some((16, big)));
    }
}
