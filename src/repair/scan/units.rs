// Distinguish start codes from similarly sized MP4 units.
use super::{Codec, Scanner, Shape, frames, number};

impl Scanner {
    pub(super) fn prefixed(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        // Lengths from 256 to 511 look like start codes. Also record
        // isolated slices so they stay out of the AAC samples.
        if let Some(end) = self.unit(b, pos) {
            return Some(end);
        }
        self.hit(pos, pos + 4, coded(&b[3..])?, 1);
        None
    }
}

/// A following unit allows larger slices. Never include the next
/// length in the test for start code emulation inside a short slice.
pub(super) fn picture(codec: &Codec, b: &[u8], row: bool) -> bool {
    let head = &b[..b.len().min(256)];
    if !row || number(&b[..4]) < 256 {
        return frames::slice(codec, head);
    }
    let mut relaxed = head.to_vec();
    relaxed[..4].copy_from_slice(&[0, 0, 16, 0]);
    frames::slice(codec, &relaxed)
}

/// Interleaved multichannel PCM can put much more than 16 KiB
/// between pictures. Allow those gaps on audio block boundaries.
pub(super) fn spaced(end: u64, start: u64, limit: u64) -> bool {
    let Some(gap) = start.checked_sub(end) else {
        return false;
    };
    gap < limit / 64 || gap <= limit / 4 && gap.is_multiple_of(1024)
}

fn avc_header(a: u8, c: u8) -> bool {
    match a {
        0x65 | 0x61 | 0x41 | 0x21 | 0x01 | 0x25 | 0x45 => c & 128 != 0,
        0x67 | 0x27 => matches!(c, 66 | 77 | 88 | 100 | 110 | 122 | 244),
        0x68 | 0x28 => c & 128 != 0,
        9 => c & 31 == 16,
        _ => false,
    }
}

/// The kind of a unit behind a start code.
fn coded(b: &[u8]) -> Option<Shape> {
    let (a, c) = (*b.first()?, *b.get(1)?);
    if avc_header(a, c) {
        return Some(Shape::AvcStream);
    }
    let hevc = matches!(a >> 1, 0..=9 | 16..=21 | 32..=35 | 39);
    if a & 129 == 0 && c == 1 && hevc {
        return Some(Shape::HevcStream);
    }
    let slice = (1..=0xaf).contains(&a) && c >> 3 != 0;
    let ext = a == 0xb5 && matches!(c >> 4, 1 | 2 | 8);
    (slice || matches!(a, 0xb3 | 0xb8) || ext).then_some(Shape::MpegStream)
}

#[test]
fn a_short_picture_stops_before_the_suffix_length() {
    let mut b = [0, 0, 0, 6, 2, 1, 128, 11, 12, 13, 0, 0, 0, 6, 80, 1];
    assert!(picture(&Codec::Hevc, &b, true));
    b[7..10].copy_from_slice(&[0, 0, 1]);
    assert!(!picture(&Codec::Hevc, &b, true));
}

#[test]
fn large_audio_blocks_preserve_the_chain_but_random_gaps_do_not() {
    use super::{Hit, join};

    let chain = |gap: u64| {
        let mut hits = vec![];
        let mut start = 0;
        for i in 0..6 {
            let end = start + 300 + i;
            hits.push(Hit {
                range: start..end,
                shape: Shape::Hevc,
                weight: 1,
            });
            start = end + gap;
        }
        join(hits)
    };
    assert_eq!(chain(36 * 1024)[0].pieces.len(), 6);
    assert!(chain(36 * 1024 + 1).is_empty());
}
