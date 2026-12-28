// Report decoded flash and click onsets on the indexed playback timeline.
use bear_player::Media;
use std::path::Path;
fn main() {
    let path = std::env::args_os().nth(1).unwrap();
    let mut m = Media::playback(Path::new(&path)).unwrap();
    assert!(m.is_streaming() && !m.frames.is_empty() && !m.samples.is_empty());
    let mut last = false;
    for i in 0..30 {
        m.prepare(i).unwrap();
        let lit = m.frames[0][0] > 128;
        if lit && !last {
            println!("video {:.9}", m.timeline.start(i, m.fps))
        }
        last = lit;
    }
    let mut next = 0;
    for i in 0..(m.rate as usize * 11 / 10) {
        if i >= next && m.sample(i).unwrap()[0].abs() > 0.25 {
            println!("audio {:.9}", i as f64 / m.rate as f64);
            next = i + m.rate as usize / 8;
        }
    }
}
