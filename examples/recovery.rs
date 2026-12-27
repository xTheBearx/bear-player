// Integration check with deliberately damaged, independently muxed packets.
use bear_player::Media;
use std::path::Path;
fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut load = || Media::playback(Path::new(&args.next().unwrap())).unwrap();
    let mut clean = load();
    let mut video = load();
    let mut audio = load();
    video.enable_recovery();
    audio.enable_recovery();
    for i in 0..50 {
        clean.prepare(i).unwrap();
        video.prepare(i).unwrap();
        if i >= 25 {
            assert_eq!(clean.frames == video.frames, true, "frame {i}");
        }
    }
    assert_eq!(video.recovered, 1);
    video.prepare(0).unwrap();
    clean.prepare(0).unwrap();
    assert!(clean.frames == video.frames);
    for i in 0..80000 {
        let sample = audio.sample(i).unwrap();
        if i > 60000 {
            assert_eq!(sample, clean.sample(i).unwrap());
        }
    }
    assert_eq!(audio.recovered, 1);
}
