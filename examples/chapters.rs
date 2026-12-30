// Print the chapter list for each input file.
fn main() {
    for name in std::env::args().skip(1) {
        let m = bear_player::Media::playback(std::path::Path::new(&name)).unwrap();
        assert_eq!(
            m.chapters(),
            [(0.0, "First".into()), (0.24, "Second".into())],
            "{name}"
        );
    }
}
