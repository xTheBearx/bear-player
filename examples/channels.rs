//! Write all channels of a file as 32-bit numbers, eight for each moment, in
//! the order of WAVE files.
use bear_player::{Media, surround::front};
use std::io::Write;

fn main() -> Result<(), String> {
    let path = std::env::args_os().nth(1).ok_or("Give a file")?;
    let mut m = Media::playback(path.as_ref())?;
    let count = (m.duration() * m.rate as f64) as usize;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for i in 0..count {
        let pair = m.sample(i)?;
        for v in m.full(i).unwrap_or(front(pair)) {
            out.write_all(&v.to_le_bytes()).map_err(|e| e.to_string())?
        }
    }
    Ok(())
}
