// Inspect audio and video track selection in a recording.
use bear_player::Media;
fn main() {
    for path in std::env::args().skip(1) {
        let mut one = Media::playback(path.as_ref()).unwrap();
        if path.ends_with("styles.mkv") {
            let value = &one.subtitle_tracks()[0][0].2;
            assert!(
                value.contains("Bear test") && value.contains(r"\fs"),
                "{value}"
            );
            assert_eq!(one.languages(), ["fra"]);
            assert!(one.take_fonts()[0].len() > 4096);
            continue;
        }
        let mut two = Media::playback_track(path.as_ref(), 1).unwrap();
        assert_eq!(one.audio_tracks(), 2);
        assert_eq!(two.subtitle_tracks().len(), 1);
        assert_eq!(two.subtitle_tracks()[0][0].2.trim(), "Bear test");
        assert!(Media::playback_track(path.as_ref(), 2).is_err());
        for m in [&mut one, &mut two] {
            m.prepare(8).unwrap();
            m.prepare(1).unwrap();
        }
        assert!(one.frames == two.frames);
        assert!(
            (3000..4500)
                .any(|i| (one.sample(i).unwrap()[0] - two.sample(i).unwrap()[0]).abs() > 0.03)
        );
    }
}
