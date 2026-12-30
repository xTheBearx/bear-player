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
        let duration = whole.duration();
        let (video, audio) = (!part.frames.is_empty(), !part.samples.is_empty());
        let (mut same, mut steps, mut error) = (0, 0, None);
        // Which tenths of a second look and sound as they should.
        let mut good = String::new();
        let mut heard = 0;
        let mut t = 0.02;
        while t < duration {
            let picture = |m: &mut Media| -> Result<Vec<u8>, String> {
                let i = m.timeline.frame(t, m.fps);
                m.prepare(i)?;
                let k = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
                Ok(m.frames[k].clone())
            };
            let mut ok = false;
            let there = t < part.duration() - 0.02;
            if video && there {
                match (picture(&mut whole), picture(&mut part)) {
                    (Ok(a), Ok(b)) => ok = a == b,
                    (_, Err(e)) | (Err(e), _) => {
                        error.get_or_insert(e);
                    }
                }
            }
            same += usize::from(ok);
            good.push(if ok { '#' } else { '.' });
            if audio && there {
                let n = (t * whole.rate as f64) as usize;
                // Times in some files are rounded to a millisecond.
                let a: Vec<f32> = (0..400)
                    .filter_map(|k| Some(whole.sample(n + k).ok()?[0]))
                    .collect();
                let b: Vec<f32> = (0..600)
                    .filter_map(|k| Some(part.sample((n + k).saturating_sub(100)).ok()?[0]))
                    .collect();
                let near = a.len() == 400
                    && b.windows(400)
                        .any(|b| (0..400).step_by(7).all(|k| (a[k] - b[k]).abs() < 0.05));
                heard += usize::from(near)
            }
            steps += 1;
            t += 0.1
        }
        // Pictures which appear at any time, for files without a clock.
        let mut kept = 0;
        if video && error.is_none() && same * 2 < steps {
            let mut all = std::collections::HashSet::new();
            let list = |m: &mut Media, visit: &mut dyn FnMut(&[u8])| {
                let mut i = 0;
                while m.timeline.start(i, m.fps) < m.duration() - 1e-9 && m.prepare(i).is_ok() {
                    let k = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
                    visit(&m.frames[k]);
                    i += 1
                }
                i
            };
            list(&mut part, &mut |f| {
                all.insert(f.to_vec());
            });
            let n = list(&mut whole, &mut |f| kept += usize::from(all.contains(f)));
            kept = kept * steps / n.max(1)
        }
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
}
