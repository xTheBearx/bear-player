// Recognize Matroska blocks and their boundaries in damaged files.
use crate::containers;

/// Length of an element of a cluster. Others end the walk.
pub(super) fn element(b: &[u8]) -> Option<u64> {
    let mut s = b;
    let id = containers::vint(&mut s, true)?;
    let n = containers::vint(&mut s, false)? as u64;
    let head = (b.len() - s.len()) as u64;
    let fine = match id {
        0xa3 => block(s, n)?,
        0xa0 => matches!(s.first(), Some(0xa1 | 0x9b | 0xfb)),
        0xe7 | 0xa7 | 0xab => (1..=8).contains(&n),
        0xbf => n == 4,
        0xec => true,
        // A Cues index after the last block confirms that block's end.
        0x1c53bb6b => n > 1 && matches!(s.first(), Some(0xbb | 0xbf)),
        _ => false,
    };
    (fine && n < 1 << 26).then_some(head + n)
}

fn block(s: &[u8], n: u64) -> Option<bool> {
    let track = s.first()?;
    let flags = s.get(3)?;
    Some(track & 128 != 0 && track & 127 != 0 && flags & 0x70 == 0 && n > 4)
}

pub(super) fn cluster(b: &[u8]) -> Option<usize> {
    if !b.starts_with(&[0x1f, 0x43, 0xb6, 0x75]) {
        return None;
    }
    let mut s = &b[4..];
    containers::vint(&mut s, false)?;
    element(s)?;
    Some(b.len() - s.len())
}

#[test]
fn only_well_formed_cues_can_end_the_last_block() {
    let mut cues = [0x1c, 0x53, 0xbb, 0x6b, 0x82, 0xbb, 0x80];
    assert_eq!(element(&cues), Some(7));
    assert_eq!(element(&cues[..5]), None);
    cues[5] = 0;
    assert_eq!(element(&cues), None);
}
