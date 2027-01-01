//! Estimate the audio offset from packet order and timestamps.

use super::*;

/// Compare the order of pictures and sound in the file. Returns the time of
/// the first sound packet if the first picture is shown at zero, and the
/// number of places that tell. The packets have their places in front.
pub fn lag(video: &[(u64, Packet)], audio: &[(u64, Packet)]) -> Option<(f64, usize)> {
    let mut times: Vec<f64> = video.iter().map(|p| p.1.time).collect();
    times.sort_by(f64::total_cmp);
    let first = *times.first()?;
    let ahead = lookahead(video, &times);
    let step = span(&video.iter().map(|p| p.1).collect::<Vec<_>>()) / video.len() as f64;
    let mut found = vec![];
    let mut clock = 0.;
    let mut last = 0;
    for (pos, p) in audio {
        let k = video.partition_point(|v| v.0 < *pos);
        // The first sound after some pictures begins with the first of them,
        // or later, but before the pictures behind it.
        if k > last {
            if last > 0 {
                let early = times[last] - first - ahead as f64 * step - clock;
                let more = times.get(k).map_or(step, |t| t - times[last]);
                found.push((early, 1));
                found.push((early + more.max(step), -1))
            }
            last = k
        }
        clock += p.length as f64
    }
    consensus(found)
}

fn lookahead(video: &[(u64, Packet)], times: &[f64]) -> usize {
    // Pictures decoded in advance are stored that much earlier.
    let mut ahead = 0;
    for (k, p) in video.iter().enumerate() {
        let rank = times.partition_point(|t| *t < p.1.time);
        ahead = ahead.max(k.saturating_sub(rank))
    }
    ahead
}

/// The earliest time that agrees with most packet locations.
fn consensus(mut found: Vec<(f64, i32)>) -> Option<(f64, usize)> {
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut best = (0, 0.);
    let mut now = 0;
    for &(time, change) in &found {
        now += change;
        if now > best.0 {
            best = (now, time)
        }
    }
    (best.0 > 0).then_some((best.1, found.len() / 2))
}

#[test]
fn sound_keeps_its_place() {
    let packet = |pos: usize, time: f64, length: f32| {
        let mut p = Packet::new(pos as u64, 1, time);
        p.length = length;
        (pos as u64, p)
    };
    // One picture and two packets of sound by turns, the sound 0.3 s late.
    let video: Vec<_> = (0..50)
        .map(|i| packet(i * 10, i as f64 * 0.04, 0.04))
        .collect();
    let audio: Vec<_> = (15..100)
        .map(|i| packet(i / 2 * 10 + 1 + i % 2, 0., 0.02))
        .collect();
    let (v, n) = lag(&video, &audio).unwrap();
    assert!(n > 30 && (v - 0.28).abs() < 0.021, "{v}");
}
