// Play a file from start to end through the bounded playback path and
// report how far it got. tests/compat.py compares the output with a reference.
use bear_player::Media;
use std::io::{BufWriter, Write};

fn pictures(m: &mut Media, duration: f64, rgb: &mut impl Write) -> (usize, Option<String>) {
    let (mut frames, mut error) = (0, None);
    if !m.frames.is_empty() {
        while m.timeline.start(frames, m.fps) < duration - 1e-9 {
            if let Err(e) = m.prepare(frames) {
                error = Some(format!("frame {frames}: {e}"));
                break;
            }
            let i = frames.saturating_sub(m.origin()).min(m.frames.len() - 1);
            rgb.write_all(&m.frames[i]).unwrap();
            frames += 1;
        }
    }
    (frames, error)
}

fn sound(m: &mut Media, duration: f64, pcm: &mut impl Write, error: &mut Option<String>) -> usize {
    let mut samples = 0;
    while samples < (duration * m.rate as f64).round() as usize {
        match m.sample(samples) {
            Ok(s) => s
                .iter()
                .for_each(|v| pcm.write_all(&v.to_le_bytes()).unwrap()),
            Err(e) => {
                error.get_or_insert(format!("sample {samples}: {e}"));
                break;
            }
        }
        samples += 1;
    }

    samples
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let name = args.next().expect("media path");
    let mut rgb = BufWriter::new(std::fs::File::create(args.next().expect("rgb path")).unwrap());
    let mut pcm = BufWriter::new(std::fs::File::create(args.next().expect("pcm path")).unwrap());
    let mut m = match Media::playback(std::path::Path::new(&name)) {
        Ok(m) => m,
        Err(e) => {
            println!("{}", serde_json::json!({ "error": e, "stage": "open" }));
            return;
        }
    };
    let duration = m.duration();
    let (frames, mut error) = pictures(&mut m, duration, &mut rgb);
    let audio = !m.samples.is_empty();
    let samples = if audio {
        sound(&mut m, duration, &mut pcm, &mut error)
    } else {
        0
    };
    println!(
        "{}",
        serde_json::json!({
            "error": error, "stage": "play", "w": m.w, "h": m.h, "fps": m.fps,
            "frames": frames, "rate": if audio { m.rate } else { 0 }, "samples": samples,
            "duration": duration, "tracks": m.audio_tracks(), "streaming": m.is_streaming(),
        })
    );
}
