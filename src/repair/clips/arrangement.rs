//! Build a continuous timeline from recovered picture runs and audio packets.
use super::*;

#[derive(Default)]
struct Tape {
    list: Vec<Packet>,
    end: f64,
}

#[derive(Clone, Copy)]
struct Window {
    from: f64,
    to: f64,
    at: f64,
}

impl Tape {
    fn add(&mut self, part: &Part, list: &[Packet], window: Window) -> Option<()> {
        if let Kind::Pcm(stride, unit, _) = part.kind {
            if stride == 0 || unit == 0 || part.track.rate == 0 {
                return None;
            }
            let rate = part.track.rate as f64 / unit as f64;
            return self.pcm(list, window, (stride as u64, rate, unit as u64));
        }
        let Window { from, to, at } = window;
        let mut first = true;
        for p in list {
            let half = p.length as f64 / 2.;
            if p.time + half < from || p.time + half > to {
                continue;
            }
            let start = at + p.time - from;
            if first && (start - self.end).abs() > p.length as f64 {
                self.end = start.max(self.end)
            }
            first = false;
            let mut p = *p;
            p.time = self.end;
            self.end += p.length as f64;
            self.list.push(p)
        }
        Some(())
    }

    fn pcm(
        &mut self,
        list: &[Packet],
        window: Window,
        (stride, rate, unit): (u64, f64, u64),
    ) -> Option<()> {
        let Window { from, to, at } = window;
        let count = |t: f64| (t * rate).round().max(0.) as u64;
        let have = count(self.end);
        let want = count(at + (-from).max(0.));
        // Validate against the MP4 sample counter before expanding any gap.
        if !at.is_finite() || !from.is_finite() || want.max(have) > u32::MAX as u64 / unit {
            return None;
        }
        let gap = want.saturating_sub(have);
        // Ignore tiny rounding gaps within a track.
        if have == 0 || gap >= 3 {
            self.silence(gap, stride, rate)?;
        }
        self.copy_samples(list, count(from)..count(to), stride, rate);
        Some(())
    }
    fn copy_samples(&mut self, list: &[Packet], window: Range<u64>, stride: u64, rate: f64) {
        let Range {
            start: from,
            end: to,
        } = window;
        let mut now = 0;
        for p in list {
            let n = p.size as u64 / stride;
            let a = from.clamp(now, now + n);
            let b = to.clamp(now, now + n);
            if b > a {
                let pos = p.pos + (a - now) * stride;
                self.push(pos, (b - a) * stride, (b - a) as f64 / rate)
            }
            now += n;
        }
    }
    fn silence(&mut self, mut gap: u64, stride: u64, rate: f64) -> Option<()> {
        let batch = ((1 << 16) / stride).max(1);
        while gap > 0 {
            index::active()?;
            let n = gap.min(batch);
            self.push(SILENCE, n * stride, n as f64 / rate);
            gap -= n
        }
        Some(())
    }
    fn push(&mut self, pos: u64, n: u64, length: f64) {
        let mut p = Packet::new(pos, n as usize, self.end);
        p.length = length as f32;
        p.key = true;
        self.end += length;
        self.list.push(p)
    }
}

struct Timeline {
    places: Vec<Vec<(u64, Packet)>>,
    audio: Vec<usize>,
    tapes: Vec<Tape>,
    video: Vec<Packet>,
    main: Option<usize>,
    start: u64,
    bias: Option<f64>,
    at: f64,
    clips: Vec<Clip>,
}

impl Timeline {
    fn new(parts: &[Part], start: u64, bias: Option<f64>) -> Self {
        Self {
            places: parts.iter().map(places).collect(),
            audio: (0..parts.len())
                .filter(|&i| parts[i].track.codec.audio())
                .collect(),
            tapes: parts.iter().map(|_| Tape::default()).collect(),
            video: vec![],
            main: main(parts),
            start,
            bias,
            at: 0.,
            clips: vec![],
        }
    }

    fn push(&mut self, range: &Range<u64>, length: f64) {
        self.clips.push(Clip {
            place: range.clone(),
            length,
        });
        self.at += length;
    }

    fn sound_only(&mut self, parts: &[Part], range: &Range<u64>) -> Option<()> {
        let mut length = 0f64;
        let window = Window {
            from: 0.,
            to: f64::INFINITY,
            at: self.at,
        };
        for &i in &self.audio {
            let list = rebased(within(&self.places[i], range));
            length = length.max(span(&list));
            self.tapes[i].add(&parts[i], &list, window)?;
        }
        if length > 0. {
            self.push(range, length);
        }
        Some(())
    }

    fn pictures(&mut self, shown: &[(u64, Packet)]) -> Option<f64> {
        let mut list: Vec<Packet> = shown.iter().map(|p| p.1).collect();
        let first = list.first()?.time;
        let length = span(&list);
        for p in &mut list {
            p.time += self.at - first;
            p.broken = false;
        }
        self.video.extend(list);
        Some(length)
    }

    fn add(&mut self, parts: &[Part], run: &Run, last: bool) -> Option<()> {
        let Some(main) = self.main else {
            return self.sound_only(parts, &run.range);
        };
        let mut shown = run.shown.clone();
        if parts[main].uneven {
            scale_to_sound(&mut shown, self.audio_duration(&run.range));
        }
        let length = self.pictures(&shown)?;
        let whole = run.range.start < self.start.saturating_add(64);
        for &i in &self.audio {
            let sound = within(&self.places[i], &run.range);
            let from = offset(&mut self.bias, whole, lag(&shown, sound));
            let tail = last && (whole || !matches!(parts[i].kind, Kind::Pcm(..)));
            let to = from + length + if tail { 1. } else { 0. };
            let window = Window {
                from,
                to,
                at: self.at,
            };
            self.tapes[i].add(&parts[i], &rebased(sound), window)?;
        }
        self.push(&run.range, length);
        Some(())
    }

    // Phone recordings may change frame rate. The audio supplies the clock.
    fn audio_duration(&self, range: &Range<u64>) -> f64 {
        let packets = self.audio.iter().map(|&i| within(&self.places[i], range));
        let durations = packets.map(|s| s.iter().map(|p| p.1.length as f64).sum());
        durations.fold(0., f64::max)
    }

    fn finish(mut self, parts: &mut [Part]) -> Vec<Clip> {
        for (i, (part, tape)) in parts.iter_mut().zip(self.tapes).enumerate() {
            if Some(i) == self.main {
                part.track.packets = std::mem::take(&mut self.video);
            } else if part.track.codec.audio() {
                part.track.packets = tape.list;
            } else if self.clips.len() != 1 {
                // Data between the clips cannot be placed.
                part.track.packets.clear();
            }
        }
        self.clips
    }
}

fn offset(bias: &mut Option<f64>, whole: bool, lag: Option<(f64, usize)>) -> f64 {
    let Some((v, n)) = lag else { return 0. };
    if !whole {
        return bias.unwrap_or(0.) - v;
    }
    if n > 8 {
        bias.get_or_insert(v);
    }
    0.
}

/// Join media runs. The optional bias is the known offset of synchronized sound.
pub fn arrange(
    parts: &mut [Part],
    runs: &[Run],
    start: u64,
    bias: Option<f64>,
) -> Option<Vec<Clip>> {
    let mut timeline = Timeline::new(parts, start, bias);
    for (i, run) in runs.iter().enumerate() {
        index::active()?;
        timeline.add(parts, run, i + 1 == runs.len())?;
    }
    Some(timeline.finish(parts))
}

#[test]
fn pcm_window_keeps_whole_samples_and_inserts_leading_silence() {
    let mut tape = Tape::default();
    let samples = [Packet::new(100, 80, 0.)];
    let window = Window {
        from: 0.25,
        to: 0.75,
        at: 0.5,
    };
    tape.pcm(&samples, window, (4, 16., 1)).unwrap();
    assert_eq!(tape.list.len(), 2);
    assert_eq!((tape.list[0].pos, tape.list[0].size), (SILENCE, 32));
    assert_eq!((tape.list[1].pos, tape.list[1].size), (116, 32));
    assert_eq!(tape.end, 1.);
}

#[test]
fn only_a_reliable_whole_recording_establishes_bias() {
    let mut bias = None;
    assert_eq!(offset(&mut bias, true, Some((0.25, 8))), 0.);
    assert_eq!(bias, None);
    assert_eq!(offset(&mut bias, true, Some((0.5, 9))), 0.);
    assert_eq!(offset(&mut bias, false, Some((0.125, 3))), 0.375);
    assert_eq!(bias, Some(0.5));
}

#[test]
fn duration_overflow_is_refused_before_expanding_audio_gaps() {
    for at in [u32::MAX as f64, f64::INFINITY, f64::NAN] {
        let window = Window {
            from: 0.,
            to: 1.,
            at,
        };
        let mut tape = Tape::default();
        assert!(tape.pcm(&[], window, (4, 1., 2)).is_none());
        assert!(tape.list.is_empty());
    }
}

#[test]
fn cancelled_silence_does_not_allocate_the_first_batch() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let flag = Arc::new(AtomicBool::new(false));
    let mut tape = Tape::default();
    let result = index::interruptible(flag.clone(), || {
        flag.store(true, Ordering::Relaxed);
        tape.silence(1 << 20, 4, 48000.)
            .ok_or_else(|| "cancelled".to_string())
    });
    assert!(result.is_err());
    assert!(tape.list.is_empty());
}
