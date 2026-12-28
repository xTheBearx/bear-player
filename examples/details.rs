// Print what a file is and what made it.
fn main() {
    for name in std::env::args().skip(1) {
        let path = std::path::Path::new(&name);
        let mut media = bear_player::Media::playback(path);
        if let Err(e) = &media {
            println!("{name}: {e}")
        }
        let details = bear_player::details(path, media.as_mut().ok());
        println!("{}[{}]\n", details.text(), details.summary.join(" · "))
    }
}
