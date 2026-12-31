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
    // Allow one 16-bit quantization step and a little floating-point error.
    const LIMIT: f32 = 1.25 / 32768.;
    let mut first = None;
    let mut peak = 0.0f32;
    let mut energy = 0.0f64;
    let mut audible = false;
    let mut probes = Vec::new();
    for i in 0..n {
        let actual = player.sample(i)?;
        let expected = reference.sample(i)?;
        if i % (n / 31).max(1) == 0 || i + 1 == n {
            probes.push((i, actual));
        }
        for ch in 0..2 {
            if !actual[ch].is_finite() || !expected[ch].is_finite() {
                return Err(format!("Non-finite sample at frame {i}"));
            }
            audible |= expected[ch].abs() > LIMIT;
            let diff = (actual[ch] - expected[ch]).abs();
            if diff > LIMIT && first.is_none() {
                first = Some((i, ch, actual[ch], expected[ch]));
            }
            peak = peak.max(diff);
            energy += f64::from(diff).powi(2);
        }
    }
    println!(
        "{} Hz, {n} frames, peak error {peak:.8}, RMS error {:.8}",
        player.rate,
        (energy / (2. * n as f64)).sqrt()
    );
    if !audible {
        return Err("Reference is silent or below tolerance".into());
    }
    // Reopen so a first seek must initialize state without a sequential pass.
    drop(player);
    let mut seek = Media::playback(Path::new(&paths[0]))?;
    for &(i, expected) in probes.iter().rev() {
        if seek.sample(i)? != expected {
            return Err(format!("Seek differs from linear playback at frame {i}"));
        }
    }
    println!(
        "{} reverse seek probes matched linear playback",
        probes.len()
    );
    if let Some((i, ch, value, want)) = first {
        return Err(format!(
            "First difference at frame {i}, channel {}. Player {value}, reference {want}.",
            ch + 1
        ));
    }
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
