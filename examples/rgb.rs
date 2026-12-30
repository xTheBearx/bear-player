// Stream RGB frames for comparison with reference pictures.
use std::io::{Write, stdout};
fn main() {
    let m =
        bear_player::Media::open(std::path::Path::new(&std::env::args().nth(1).unwrap())).unwrap();
    let mut w = stdout().lock();
    for frame in m.frames {
        w.write_all(&frame).unwrap()
    }
}
