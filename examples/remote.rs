// Compare network playback with the corresponding local recording.
use bear_player::Media;
use std::path::Path;

fn compare_radio(m: &mut Media, path: &Path) {
    let expected = Media::open(path).unwrap();
    let mut samples = bear_player::surround::Pcm::default();
    while let Some(mut packet) = m.radio_packet().unwrap() {
        assert!(!packet.is_empty());
        samples.append(&mut packet);
        assert!(samples.len() <= expected.samples.len())
    }
    assert_eq!(samples, expected.samples[..]);
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let url = args.next().unwrap();
    let path = args.next().unwrap();
    let mut m = Media::playback_track(Path::new(&url), 0).unwrap();
    if m.is_radio() {
        compare_radio(&mut m, Path::new(&path));
        return;
    }
    let mut expected = Media::playback(Path::new(&path)).unwrap();
    assert_eq!(m.duration(), expected.duration());
    if !m.frames.is_empty() {
        for i in [0, 1, 26, 45, 7, 2, 0] {
            m.prepare(i).unwrap();
            expected.prepare(i).unwrap();
            assert_eq!(m.frames[0], expected.frames[0])
        }
    }
    if !m.samples.is_empty() {
        for i in [0, 1011, 30729, 12000, 1444, 0] {
            assert_eq!(m.sample(i).unwrap(), expected.sample(i).unwrap())
        }
    }
}
