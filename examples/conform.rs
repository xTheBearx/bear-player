// Print a digest of every decoded picture before colour conversion.
// tests/conform.py compares the digests with a reference decoder.
use bear_player::Media;
use sha2::{Digest, Sha256};
fn main() {
    bear_player::native_pictures(true);
    let name = std::env::args_os().nth(1).expect("media path");
    let dump = std::env::args_os().nth(2);
    let mut dump = dump.map(|p| std::fs::File::create(p).unwrap());
    let mut m = match Media::playback(std::path::Path::new(&name)) {
        Ok(m) => m,
        Err(e) => {
            println!("error open: {e}");
            return;
        }
    };
    let mut i = 0;
    let duration = m.duration();
    while !m.frames.is_empty() && m.timeline.start(i, m.fps) < duration - 1e-9 {
        if let Err(e) = m.prepare(i) {
            println!("error frame {i}: {e}");
            return;
        }
        let at = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
        let digest = Sha256::digest(&m.frames[at]);
        let text: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        println!("{text} {}", m.frames[at].len());
        if let Some(f) = &mut dump {
            std::io::Write::write_all(f, &m.frames[at]).unwrap();
        }
        i += 1;
    }
}
