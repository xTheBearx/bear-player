// Compare playback of a damaged or partly downloaded file with the whole one.
// tests/partial.py makes the files.
use bear_player::Media;
use std::path::Path;
fn play(name: &str) -> Result<Media, String> {
    let mut m = Media::playback(Path::new(name))?;
    m.enable_recovery();
    Ok(m)
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut whole = play(&args[0]).expect("whole file");
    for name in &args[1..] {
        let mut part = match play(name) {
            Ok(m) => m,
            Err(e) => {
                println!("{}", serde_json::json!({ "file": name, "error": e }));
                continue;
            }
        };
        compare(name, &mut whole, &mut part);
    }
}

fn picture(m: &mut Media, t: f64) -> Result<Vec<u8>, String> {
    let i = m.timeline.frame(t, m.fps);
    m.prepare(i)?;
    Ok(frame(m, i).ok_or("No picture at this time")?.to_vec())
}

fn frame(m: &Media, i: usize) -> Option<&[u8]> {
    let index = i.saturating_sub(m.origin());
    m.frames
        .get(index)
        .or_else(|| m.frames.last())
        .map(Vec::as_slice)
}

fn near(whole: &mut Media, part: &mut Media, t: f64) -> bool {
    let n = (t * whole.rate as f64) as usize;
    // Times in some files are rounded to a millisecond.
    let a: Vec<f32> = (0..400)
        .filter_map(|k| Some(whole.sample(n + k).ok()?[0]))
        .collect();
    let b: Vec<f32> = (0..600)
        .filter_map(|k| Some(part.sample((n + k).saturating_sub(100)).ok()?[0]))
        .collect();
    a.len() == 400
        && b.windows(400)
            .any(|b| (0..400).step_by(7).all(|k| (a[k] - b[k]).abs() < 0.05))
}

fn list(m: &mut Media, mut visit: impl FnMut(&[u8])) -> usize {
    let mut i = 0;
    while m.timeline.start(i, m.fps) < m.duration() - 1e-9 && m.prepare(i).is_ok() {
        let Some(bytes) = frame(m, i) else { break };
        visit(bytes);
        i += 1;
    }
    i
}

// Pictures which appear at any time, for files without a clock.
fn retained(whole: &mut Media, part: &mut Media, steps: usize) -> usize {
    let mut kept = 0;
    let mut all = std::collections::HashSet::new();
    list(part, |f| {
        all.insert(f.to_vec());
    });
    let n = list(whole, |f| kept += usize::from(all.contains(f)));
    kept * steps / n.max(1)
}

#[derive(Default)]
struct Comparison {
    same: usize,
    steps: usize,
    error: Option<String>,
    good: String,
    heard: usize,
}

fn sample(whole: &mut Media, part: &mut Media) -> Comparison {
    let mut result = Comparison::default();
    let duration = whole.duration();
    let (video, audio) = (!part.frames.is_empty(), !part.samples.is_empty());
    let mut t = 0.02;
    while t < duration {
        let mut ok = false;
        let there = t < part.duration() - 0.02;
        if video && there {
            match (picture(whole, t), picture(part, t)) {
                (Ok(a), Ok(b)) => ok = a == b,
                (_, Err(e)) | (Err(e), _) => {
                    result.error.get_or_insert(e);
                }
            }
        }
        result.same += usize::from(ok);
        result.good.push(if ok { '#' } else { '.' });
        if audio && there && near(whole, part, t) {
            result.heard += 1;
        }
        result.steps += 1;
        t += 0.1;
    }
    result
}

fn compare(name: &str, whole: &mut Media, part: &mut Media) {
    let duration = whole.duration();
    let video = !part.frames.is_empty();
    let Comparison {
        same,
        steps,
        error,
        good,
        heard,
    } = sample(whole, part);
    let kept = if video && error.is_none() && same * 2 < steps {
        retained(whole, part, steps)
    } else {
        0
    };
    println!(
        "{}",
        serde_json::json!({
            "file": name, "error": error, "kept": kept.max(same) as f64 / steps as f64,
                "video": same as f64 / steps as f64,
            "audio": heard as f64 / steps as f64, "duration": part.duration(),
            "whole": duration, "missing": part.missing(), "map": good,
            "notice": part.notice(),
        })
    );
}

#[test]
fn frame_lookup_handles_empty_and_out_of_range_frames() {
    let mut m = Media::decode(b"YUV4MPEG2 W2 H1 F2:1 Cmono\nFRAME\n\x10\xeb").unwrap();
    assert_eq!(frame(&m, usize::MAX), frame(&m, 0));
    m.frames.clear();
    assert_eq!(frame(&m, 0), None);
}
