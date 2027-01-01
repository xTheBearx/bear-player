//! Read the display size and colour signal from SPS data.

use super::*;

/// Size of the pictures of a sequence parameter set, without the bytes that
/// keep start codes apart.
pub fn area(set: &[u8]) -> Option<[usize; 2]> {
    let s = Sequence::parse(&mut Bits::new(set.get(2..)?))?.1;
    Some([s.window[2], s.window[3]])
}

/// Colour signal from the SPS, before any display conversion.
pub fn signal(sps: &[u8]) -> Option<crate::color::Signal> {
    if sps.first()? >> 1 != 33 {
        return None;
    }
    let mut b = Vec::new();
    unescape(sps.get(2..)?, &mut b);
    Sequence::parse(&mut Bits::new(&b))?.1.signal
}
