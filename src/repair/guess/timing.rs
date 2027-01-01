//! Estimate recording rates from the longest uninterrupted packet run.
use super::*;

#[derive(Debug, Clone, Copy)]
struct Pace {
    fps: f64,
    count: usize,
}

fn count(part: &Part, range: &std::ops::Range<u64>) -> (usize, f64) {
    let packets = part.track.packets.iter();
    let inside = packets.filter(|p| range.contains(&clips::place(&part.track, p)));
    inside.fold((0, 0.), |(n, t), p| (n + 1, t + p.length as f64))
}

fn measured(video: &Part, audio: &Part, runs: &[Run]) -> Option<Pace> {
    let range = runs
        .iter()
        .map(|r| &r.range)
        .max_by_key(|r| r.end - r.start)?;
    let frames = count(video, range).0;
    let seconds = count(audio, range).1;
    if frames <= 20 || !seconds.is_finite() || seconds <= 0.5 {
        return None;
    }
    Some(Pace {
        fps: frames as f64 / seconds,
        count: frames,
    })
}

impl Pace {
    /// Keep the current audio rate and common frame rates first in a tie.
    fn closest(self, own: usize, rates: &[usize], choices: &[f64]) -> Option<(usize, f64)> {
        let mut best = (f64::MAX, own, self.fps);
        for (k, &rate) in rates.iter().enumerate() {
            let pace = self.fps * rate as f64 / own as f64;
            for (i, &v) in choices.iter().enumerate() {
                let off = (pace / v).ln().abs();
                let cost = off + (i as f64 * 0.25 + k as f64) * 0.7 / self.count as f64;
                if cost < best.0 {
                    best = (cost, rate, v);
                }
            }
        }
        let slack = (20. / self.count as f64).max(0.02);
        (best.0 < slack).then_some((best.1, best.2))
    }

    fn tune(self, audio: &mut Part, told: Option<f64>) -> (Option<f64>, bool) {
        let own = audio.track.rate;
        let rates = if audio.model.is_empty() {
            sound::twins(audio)
        } else {
            vec![own]
        };
        let choices = if told.is_some() {
            told.as_slice()
        } else {
            &COMMON
        };
        if let Some((rate, fps)) = self.closest(own, &rates, choices) {
            let factor = own as f64 / rate as f64;
            audio.track.rate = rate;
            audio.step *= factor;
            stretch(&mut audio.track.packets, factor);
            (Some(fps), false)
        } else {
            // Phone cameras may vary the frame rate with the available light.
            (told.or(Some(self.fps)), told.is_none())
        }
    }
}

fn set_video(p: &mut Part, runs: &mut [Run], fps: f64) {
    let factor = 1. / fps / p.step;
    stretch(&mut p.track.packets, factor);
    for run in runs {
        stretch(run.shown.iter_mut().map(|p| &mut p.1), factor);
    }
    p.step = 1. / fps;
    p.track.fps = fps;
}

fn clocks(parts: &mut [Part], runs: &mut [Run]) -> Option<f64> {
    let v = parts
        .iter()
        .position(|p| p.model.is_empty() && !p.track.codec.audio())?;
    let mut fps = (!parts[v].open).then(|| 1. / parts[v].step);
    if let Some(s) = parts.iter().position(|p| p.track.codec.audio())
        && let Some(pace) = measured(&parts[v], &parts[s], runs)
    {
        let (chosen, uneven) = pace.tune(&mut parts[s], fps);
        fps = chosen;
        parts[v].uneven |= uneven;
    }
    let known = fps.filter(|v| *v != 0.);
    set_video(&mut parts[v], runs, known.unwrap_or(30.));
    known.is_none().then_some(30.)
}

/// Choose missing rates and describe the tracks. Return any assumed frame rate.
pub fn settle(parts: &mut [Part], runs: &mut [Run]) -> Option<f64> {
    let assumed = clocks(parts, runs);
    for p in parts.iter_mut().filter(|p| p.model.is_empty()) {
        p.model = model(p).unwrap_or_default()
    }
    assumed
}

fn stretch<'a>(list: impl IntoIterator<Item = &'a mut Packet>, factor: f64) {
    for p in list {
        p.time *= factor;
        p.length *= factor as f32
    }
}

#[test]
fn exact_audio_rate_wins_but_distant_frame_rates_are_not_forced() {
    let film = Pace {
        fps: 24.,
        count: 2400,
    };
    assert_eq!(
        film.closest(48000, &[48000, 44100], &COMMON),
        Some((48000, 24.))
    );
    assert_eq!(film.closest(48000, &[48000], &[30.]), None);
    let shifted = Pace {
        fps: 24. * 48000. / 44100.,
        ..film
    };
    assert_eq!(
        shifted.closest(48000, &[48000, 44100], &[24.]),
        Some((44100, 24.))
    );
}

#[test]
fn missing_clock_is_reported_only_when_a_default_is_needed() {
    let video = |step| plain(Track::new(Codec::Jpeg, "jpeg"), Kind::Jpeg, step);
    let mut unknown = [video(0.)];
    assert_eq!(clocks(&mut unknown, &mut []), Some(30.));
    assert_eq!(unknown[0].step, 1. / 30.);
    let mut given = [video(1. / 25.)];
    assert_eq!(clocks(&mut given, &mut []), None);
    assert_eq!(given[0].track.fps, 25.);
    assert_eq!(clocks(&mut [], &mut []), None);
}
