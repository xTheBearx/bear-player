//! Check DVD navigation limits and conditional jumps.

use super::*;

#[test]
fn interleaved_nav_bounds() {
    use std::io::Cursor;
    let mut bytes = vec![0; 6144];
    for (i, nav) in bytes.as_chunks_mut::<2048>().0.iter_mut().enumerate() {
        nav[1024..1031].copy_from_slice(&[0, 0, 1, 0xbf, 3, 0xfa, 1]);
        nav[1031 + 25] = 1;
        nav[1031 + 27] = if i == 1 { 2 } else { 1 };
    }
    let scan = |data: &[u8], mut budget| {
        let mut reader = [Cursor::new(data)];
        disc::units(&mut reader, &[0, 6144], (0, 6144), &mut budget)
    };
    assert_eq!(scan(&bytes, 3), Some(vec![(0, 2048), (4096, 6144)]));
    assert!(scan(&bytes, 2).is_none());
    assert!(scan(&bytes[..6143], 3).is_none());
    for offset in [1027, 1031 + 25, 1031 + 27, 2048 + 1027] {
        let mut broken = bytes.clone();
        broken[offset] = 0;
        assert!(scan(&broken, 3).is_none())
    }
    bytes[1031 + 8..1031 + 12].fill(255);
    assert!(scan(&bytes, 3).is_none())
}

#[test]
fn jump_conditions() {
    let r = Registers {
        title: 1,
        chapter: 2,
        angle: 1,
        general: Default::default(),
        volume_title: Some(3),
    };
    for (op, expected) in [true, false, false, true, false, false, true, true]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            r.allows(&[0x30, (op as u8) << 4 | 5, 0, 2, 0, 1, 0x85, 0x87], 1),
            expected
        );
    }
    assert!(r.allows(&[0x30, 0x12, 0, 0, 0, 1, 0x83, 0x84], 1));
    assert!(r.allows(&[0x30, 0x52, 0, 0, 0, 1, 0x88, 0x87], 1));
    assert!(!r.allows(&[0x30, 0x32, 0, 0, 0, 1, 0x83, 0x00], 1));
    assert!(!r.allows(&[0x30, 0xa2, 0, 0, 0, 1, 0x83, 0x85], 1));
}

#[test]
fn program_bounds() {
    let mut r = Registers::default();
    assert!(r.clone().run(&[0, 1, 0, 0, 0, 0, 0, 1], 1).is_none());
    assert!(r.clone().run(&[0, 1, 0, 0, 0, 0, 0, 0], 1).is_none());
    assert!(r.clone().run(&[0x30, 0x32, 0, 0, 0, 1, 0, 1], 1).is_none());
    assert!(r.clone().run(&[0x71, 0, 0, 16, 0, 1, 0, 0], 1).is_none());
    let code = [
        [0x71, 0, 0, 0, 255, 255, 0, 0],
        [0x73, 0, 0, 0, 0, 1, 0, 0],
        [0, 0xa1, 0, 0, 255, 255, 0, 4],
        [0x30, 2, 0, 0, 0, 1, 0, 0],
    ]
    .concat();
    assert_eq!(r.run(&code, 1), Some(&code[24..]));
}

#[test]
fn branch_targets_distinguish_chains_and_programs_in_the_current_chain() {
    let chain = Chain {
        ptt: &[0, 2, 0, 1, 0, 2, 0, 3, 0, 3, 0, 1],
        start: 0,
        chapter: 1,
        total: 3,
        chain: 2,
        code: &[],
    };
    let path = Path::new("VTS_01_0.IFO/Title 01.dvd");
    let resolve = |op, n| chain.destination(path, &[], &[0x20, op, 0, 0, 0, 0, 0, n]);
    assert_eq!(resolve(4, 3), Some((path.to_owned(), 3)));
    assert_eq!(resolve(6, 3), Some((path.to_owned(), 2)));
    assert_eq!(resolve(6, 2), None);
}
