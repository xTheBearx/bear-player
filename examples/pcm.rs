use std::io::{Write, stdout};
fn main() {
    let m =
        bear_player::Media::open(std::path::Path::new(&std::env::args().nth(1).unwrap())).unwrap();
    let mut w = stdout().lock();
    for s in m.samples.into_iter().flatten() {
        w.write_all(&s.to_le_bytes()).unwrap()
    }
}
