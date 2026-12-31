//! Compare real encoder samples with a trusted PCM export without resampling,
//! normalizing, trimming, or asking the reference decoder to run on this host.
use bear_player::Media;
use std::{env, path::Path};

fn main() -> Result<(), String> {
    let paths: Vec<_> = env::args_os().skip(1).collect();
    if paths.len() != 2 {
        return Err("Expected an encoded recording and a matching PCM WAV".into());
    }
    let mut player = Media::playback(Path::new(&paths[0]))?;
    let mut reference = Media::playback(Path::new(&paths[1]))?;

    let n = sample_count(&player, &reference)?;
    let mut stats = Differences::default();
    let mut probes = Vec::new();
    for i in 0..n {
        let actual = player.sample(i)?;
        let expected = reference.sample(i)?;
        if i % (n / 31).max(1) == 0 || i + 1 == n {
            probes.push((i, actual));
        }
        stats.record(i, actual, expected)?;
    }
    stats.report(player.rate, n)?;
    // Reopen so a first seek must initialize state without a sequential pass.
    drop(player);
    verify_seeks(Path::new(&paths[0]), &probes)?;
    stats.check()
}

#[derive(Default)]
struct Differences {
    first: Option<(usize, usize, f32, f32)>,
    peak: f32,
    energy: f64,
    audible: bool,
}

impl Differences {
    fn record(&mut self, i: usize, actual: [f32; 2], expected: [f32; 2]) -> Result<(), String> {
        // Allow one 16-bit quantization step and a little floating-point error.
        const LIMIT: f32 = 1.25 / 32768.;
        for ch in 0..2 {
            if !actual[ch].is_finite() || !expected[ch].is_finite() {
                return Err(format!("Non-finite sample at frame {i}"));
            }
            self.audible |= expected[ch].abs() > LIMIT;
            let diff = (actual[ch] - expected[ch]).abs();
            if diff > LIMIT && self.first.is_none() {
                self.first = Some((i, ch, actual[ch], expected[ch]));
            }
            self.peak = self.peak.max(diff);
            self.energy += f64::from(diff).powi(2);
        }
        Ok(())
    }

    fn report(&self, rate: u32, n: usize) -> Result<(), String> {
        let peak = self.peak;
        println!(
            "{} Hz, {n} frames, peak error {peak:.8}, RMS error {:.8}",
            rate,
            (self.energy / (2. * n as f64)).sqrt()
        );
        if !self.audible {
            return Err("Reference is silent or below tolerance".into());
        }
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        if let Some((i, ch, value, want)) = self.first {
            return Err(format!(
                "First difference at frame {i}, channel {}. Player {value}, reference {want}.",
                ch + 1
            ));
        }
        Ok(())
    }
}

fn verify_seeks(path: &Path, probes: &[(usize, [f32; 2])]) -> Result<(), String> {
    let mut seek = Media::playback(path)?;
    for &(i, expected) in probes.iter().rev() {
        if seek.sample(i)? != expected {
            return Err(format!("Seek differs from linear playback at frame {i}"));
        }
    }
    println!(
        "{} reverse seek probes matched linear playback",
        probes.len()
    );
    Ok(())
}

fn sample_count(player: &Media, reference: &Media) -> Result<usize, String> {
    if !player.is_streaming()
        || !reference.is_streaming()
        || !player.frames.is_empty()
        || !reference.frames.is_empty()
    {
        return Err("Use two indexed audio-only files".into());
    }
    let count = |m: &Media| (m.duration() * f64::from(m.rate)).round() as usize;
    let n = count(player);
    if n == 0 || n != count(reference) || player.rate != reference.rate {
        return Err(format!(
            "Sample layout differs. Player {} Hz, {n} frames. Reference {} Hz, {} frames.",
            player.rate,
            reference.rate,
            count(reference)
        ));
    }

    Ok(n)
}

#[test]
fn first_difference_is_retained_and_both_channels_must_be_finite() {
    let mut stats = Differences::default();
    assert!(stats.report(48000, 1).is_err());
    stats.record(3, [0., 0.], [1. / 32768., 0.5]).unwrap();
    stats.record(4, [0., 0.], [1., 0.]).unwrap();
    assert_eq!(stats.first, Some((3, 1, 0., 0.5)));
    assert_eq!(stats.peak, 1.);
    assert!(stats.check().is_err());
    assert!(stats.record(5, [f32::NAN, 0.], [0., 0.]).is_err());
    assert!(stats.record(6, [0., 0.], [0., f32::INFINITY]).is_err());
}
