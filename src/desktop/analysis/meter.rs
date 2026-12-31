//! Bounded analysis of local media using the playback worker.
use super::*;

pub(super) const HZ: usize = 50;
const MAX: usize = HZ * 3600 * 12;

#[derive(Clone, Copy, Default)]
pub(super) struct Bin {
    pub peak: u8,
    pub black: bool,
}

fn black(frame: &[u8]) -> bool {
    let count = frame.len() / 3;
    if count == 0 {
        return false;
    }
    let step = count.div_ceil(4096);
    let pixels = frame.as_chunks::<3>().0.iter().step_by(step);
    let bright = pixels.filter(|p| p.iter().any(|&v| v > 22)).count();
    bright * 100 < count.div_ceil(step)
}

fn sample(m: &Playback, bin: usize) -> Bin {
    let rate = m.source.rate as usize;
    let from = bin * rate / HZ;
    let to = (bin + 1) * rate / HZ;
    let mut peak = 0f32;
    if m.source.audio {
        for n in from..to {
            // Incomplete audio cannot establish a silent interval.
            let Some([a, b]) = m.sample(n) else {
                peak = 1.;
                break;
            };
            peak = peak.max(a.abs()).max(b.abs());
        }
    }
    Bin {
        peak: (peak.clamp(0., 1.) * 255.).round() as u8,
        black: m.source.video && m.output.frames.first().is_some_and(|f| black(f)),
    }
}

type ResultOf<T> = Result<T, String>;
fn ready(m: &mut Playback, i: usize, cancel: &AtomicBool) -> ResultOf<()> {
    let start = Instant::now();
    let pos = i as f64 / HZ as f64;
    let rate = m.source.rate.max(1) as usize;
    let end = (i + 1) * rate / HZ;
    let last = if m.source.audio {
        (end as f64 - 0.5).max(0.) / rate as f64
    } else {
        pos
    };
    while !m.poll_retaining(last, pos)? {
        let expired = start.elapsed() > crate::isolation::STEP;
        if expired || cancel.load(Ordering::Relaxed) {
            return Err("Waveform analysis interrupted".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub(super) fn scan(
    path: PathBuf,
    track: usize,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Bin>, String> {
    let mut m = engine::for_export(&path, track, cancel.clone())?;
    let count = (m.duration() * HZ as f64) as usize;
    if m.source.live || m.source.still || !(1..=MAX).contains(&count) {
        return Err("Analysis needs seekable media up to 12 hours".into());
    }
    let mut bins = Vec::with_capacity(count);
    for i in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        ready(&mut m, i, &cancel)?;
        bins.push(sample(&m, i));
    }
    Ok(bins)
}

pub(super) fn peaks(bins: &[Bin]) -> Vec<u8> {
    let block = bins.len().div_ceil(2048).max(1);
    bins.chunks(block)
        .map(|chunk| chunk.iter().map(|b| b.peak).max().unwrap_or(0))
        .collect()
}

type Span = (usize, usize);
pub(super) fn quiet(bins: &[Bin], mode: usize, minimum: usize) -> Vec<Span> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (i, b) in bins.iter().enumerate() {
        if (mode == 1 && b.peak <= 2) || (mode == 2 && b.black) {
            continue;
        }
        if i - start >= minimum {
            ranges.push((start, i));
        }
        start = i + 1;
    }
    // Keep the tail so automatic advance and looping still run normally.
    ranges
}

type Timing = (f64, f64);
pub(super) fn align(bins: &[Bin], cues: &[Cue], timing: Timing) -> Option<f64> {
    let (rate, delay) = timing;
    let mut votes = [0u32; 201];
    let mut count = 0;
    for cue in cues.iter().take(4096) {
        let center = ((cue.0 * rate + delay) * HZ as f64).round() as i64;
        if !(0..bins.len() as i64).contains(&center) {
            continue;
        }
        count += 1;
        for (index, total) in votes.iter_mut().enumerate() {
            let i = center + index as i64 - 100;
            if i >= 5 && i < bins.len() as i64 && onset(bins, i as usize) {
                *total += 1;
            }
        }
    }
    offset(votes, count, delay)
}

fn offset(votes: [u32; 201], count: u32, delay: f64) -> Option<f64> {
    let scores = votes
        .windows(5)
        .enumerate()
        .map(|(i, v)| (v.iter().sum::<u32>(), i + 2));
    let (score, i) = scores.max_by_key(|&(n, i)| (n, 100 - i.abs_diff(100)))?;
    let competing = votes
        .windows(5)
        .enumerate()
        .filter(|(j, _)| (j + 2).abs_diff(i) > 8)
        .map(|(_, v)| v.iter().sum::<u32>())
        .max()
        .unwrap_or(0);
    if score < 3 || score * 4 < count || competing * 4 >= score * 3 {
        return None;
    }
    let best = (i - 2..=i + 2).max_by_key(|&j| votes[j])?;
    Some(delay + (best as f64 - 100.) / HZ as f64)
}

fn onset(bins: &[Bin], i: usize) -> bool {
    bins[i].peak > 12 && bins[i - 5..i].iter().all(|v| v.peak < 5)
}

#[test]
fn silence_black_and_onsets_are_distinct() {
    assert!(black(&[0; 27]));
    assert!(!black(&[128; 27]));
    let mut bins = vec![Bin::default(); 1050];
    let mut cues = vec![];
    for t in [3, 7, 14, 18] {
        cues.push((t as f64, t as f64 + 1., String::new()));
        bins[t * HZ + 25].peak = 80;
    }
    bins[40..140].iter_mut().for_each(|b| b.black = true);
    assert_eq!(align(&bins, &cues, (1., 0.)), Some(0.5));
    assert_eq!(align(&bins, &cues[0..1], (1., 0.)), None);
    assert_eq!(quiet(&bins, 1, 100)[0], (0, 175));
    assert_eq!(quiet(&bins, 2, 100), [(40, 140)]);
    assert_eq!(quiet(&bins, 2, 101), []);
    assert!(peaks(&vec![Bin::default(); 100_000]).len() <= 2048);
}

#[test]
fn zero_crossings_cannot_hide_a_six_khz_tone() {
    let len = 2 * 48000 * 2u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((len + 36).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(48000u32.to_le_bytes());
    wav.extend(96000u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(len.to_le_bytes());
    let cycle = [0, 12000, 17000, 12000, 0, -12000, -17000, -12000i16];
    for value in cycle.into_iter().cycle().take(96000) {
        wav.extend(value.to_le_bytes());
    }
    let mut m = Playback::new(Media::decode(&wav).unwrap()).unwrap();
    let mut bins = vec![];
    for i in 0..2 * HZ {
        ready(&mut m, i, &AtomicBool::new(false)).unwrap();
        let b = sample(&m, i);
        assert!(b.peak > 90);
        bins.push(b);
    }
    bins.push(Bin {
        peak: 180,
        black: false,
    });
    assert!(quiet(&bins, 1, 2 * HZ).is_empty());
}
