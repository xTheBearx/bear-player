// Report the dimensions, sample rate and decoded lengths of local media.
use bear_player::Media;
fn main() {
    for p in std::env::args().skip(1) {
        match Media::open(p.as_ref()) {
            Ok(m) => println!(
                "{p} {} {} {} {} {}",
                m.rate,
                m.samples.len(),
                m.frames.len(),
                m.samples.iter().flatten().fold(0u64, |h, x| h
                    .wrapping_mul(31)
                    .wrapping_add(x.to_bits() as u64)),
                m.frames
                    .iter()
                    .flatten()
                    .fold(0u64, |h, &x| h.wrapping_mul(31).wrapping_add(x as u64))
            ),
            Err(e) => println!("{e}"),
        }
    }
}
