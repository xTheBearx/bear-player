//! VC-1 prediction, codebook and header regression cases.

use super::*;
#[test]
fn vertical_ac_and_rejection() {
    let header = [0x46, 0xa1, 0x80, 0x0d];
    let data = [0, 12, 242, 168, 51, 112, 16, 224];
    let mut d = Decoder::new(&header, 16, 16).unwrap();
    let mut m = Media::default();
    assert_eq!(d.kind(&data), Some(1));
    d.packet(&mut m, &data).unwrap();
    let luma = &d.last.as_ref().unwrap().planes[0];
    assert_eq!((luma[0], luma[7 * 16]), (180, 108));
    d.reset();
    // Predicted pictures need a reference.
    assert!(d.packet(&mut m, &[0x20, 0, 0, 0]).is_none());
    assert!(d.packet(&mut m, &data[..2]).is_none());
    assert!(Decoder::new(&header[..2], 16, 16).is_none());
    assert!(Decoder::new(&[0xc6, 0xa1, 0x80, 0x0d], 16, 16).is_none());
}
#[test]
fn all_tile_values_and_differential_prediction() {
    // Exercise each prefix, including truncated and unused encodings.
    let mut masks = [0usize; 64];
    for bits in 0..8192u16 {
        let bytes = (bits << 3).to_be_bytes();
        let mut b = Bits::new(&bytes);
        b.end = 13;
        if let Some(mask) = tile(&mut b)
            && bits & ((1 << (13 - b.pos)) - 1) == 0
        {
            masks[mask as usize] += 1
        }
    }
    assert_eq!(masks, [1; 64]);
    assert!(tile(&mut Bits::new(&[0x18])).is_none());
    for (bytes, expected) in [
        ([0b01100100, 0], [true, false, false, false, false, false]),
        ([0b00001001, 0], [true, true, true, true, true, true]),
    ] {
        assert_eq!(
            bitplane(&mut Bits::new(&bytes), 3, 2).unwrap().unwrap(),
            expected
        );
    }
}
#[test]
fn code_tables_are_prefix_free() {
    fn check<const N: usize>(tables: &'static [[u32; N]]) {
        for codes in tables {
            let book = Lookup::codes(codes);
            for (i, &code) in codes.iter().enumerate().filter(|c| *c.1 > 0) {
                let width = code.ilog2() as usize;
                let bytes = (code << (32 - width)).to_be_bytes();
                let mut b = Bits::new(&bytes);
                b.end = width;
                assert_eq!((book.read(&mut b), b.pos), (Some(i), width));
                b = Bits::new(&bytes);
                b.end = width - 1;
                assert_eq!(book.read(&mut b), None);
            }
        }
    }
    check(&FIELD_ONE);
    check(&FIELD_MIXED);
    check(&INTER_CBP);
    check(&QUAD_MASK);
    check(&PAIR_MASK);
    check(&INTER_ONE);
    check(&INTER_FOUR);
    check(&IMV);
    check(&FIELD_MV);
    check(&FIRST_SHAPE);
    check(&NEXT_SHAPE);
    check(&PARTS);
}
#[test]
fn reject_invalid_quantizer_signalling() {
    for (mode, q, byte) in [(3, 1, 0), (2, 31, 0), (2, 5, 0xe0), (1, 30, 0x84)] {
        assert!(QuantMap::read(&mut Bits::new(&[byte]), mode, q).is_none());
    }
    assert!(QuantMap::read(&mut Bits::new(&[]), 1, 8).is_none());
    for byte in [0xe0, 0xc0] {
        assert!(
            QuantMap::Explicit
                .block(&mut Bits::new(&[byte]), 29, (0, 0), (1, 1))
                .is_none()
        );
    }
    for (n, mask) in [1, 2, 4, 8].into_iter().enumerate() {
        let map = QuantMap::Boundary(mask, 17);
        for (i, (x, y)) in [(0, 1), (1, 0), (2, 1), (1, 2), (1, 1)]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                map.block(&mut Bits::new(&[]), 8, (x, y), (3, 3)),
                Some(if n == i { 17 } else { 8 })
            );
        }
    }
}

/// Distinct rows expose field parity at the first and last scan lines.
/// The output deliberately spans every other line at a non-zero offset.
fn fetch_fixture(v: Vector, mode: (bool, bool), paired: bool, average: bool) -> [u8; 4] {
    let pixels = [
        8, 44, 190, 211, 199, 132, 107, 233, 244, 11, 47, 184, 35, 139, 201, 7,
    ];
    let view = View {
        data: &pixels,
        stride: 4,
        w: 4,
        h: 4,
        paired,
    };
    let area = Area {
        x: 2,
        y: 1,
        w: 2,
        h: 2,
        step: 2,
    };
    let mut out = [100; 256];
    view.fetch(((0, 0), v), area, mode, (&mut out, average));
    assert_eq!(&out[20..50], &[100; 30]);
    [out[18], out[19], out[50], out[51]]
}

#[test]
fn signed_quarter_sample_filters_and_paired_borders() {
    for (v, mode, paired, want) in [
        ([1, 2], (true, false), false, [97, 105, 205, 49]),
        ([3, 2], (false, true), false, [92, 133, 109, 76]),
        ([0, -1], (true, true), true, [50, 63, 142, 115]),
        ([-1, 0], (true, false), false, [6, 26, 203, 149]),
        ([-4, -4], (true, false), true, [199, 199, 8, 8]),
    ] {
        assert_eq!(fetch_fixture(v, mode, paired, false), want);
        let averaged = want.map(|n| ((n as u16 + 101) >> 1) as u8);
        assert_eq!(fetch_fixture(v, mode, paired, true), averaged);
    }
}

#[test]
fn field_motion_reads_only_the_signalled_light_change() {
    let mut p = Params {
        kind: P,
        pair: Some([P, P]),
        q: 12,
        ..Default::default()
    };
    // Escape, mode 2, bottom field only, intensity (+7, -1).
    let mut b = Bits::new(&[0x12, 0x8f, 0xf8]);
    assert_eq!(p.mode(&mut b), Some([None, Some((7, -1))]));
    assert_eq!(b.pos, 21);
    assert!(p.cubic && p.halfpel && !p.mixed);
    let mut short = Bits::new(&[0x12, 0x8f, 0xf8]);
    short.end = 20;
    assert_eq!(p.mode(&mut short), None);
    assert_eq!(short.pos, 15);
    // For B pictures the three-bit escape selects a mode directly.
    p.kind = B;
    let mut b = Bits::new(&[0]);
    assert_eq!(p.mode(&mut b), Some([None; 2]));
    assert_eq!(b.pos, 3);
    assert!(!p.cubic && p.halfpel && !p.mixed);
}

#[test]
fn quantizer_profiles_consume_only_their_own_bits() {
    for (map, expected, width) in [
        (QuantMap::Fixed, 8, 0),
        (QuantMap::Binary(13), 13, 1),
        (QuantMap::Explicit, 13, 3),
        (QuantMap::Implicit(22), 22, 0),
        (QuantMap::Boundary(4, 16), 16, 0),
    ] {
        let mut b = Bits::new(&[0xa0]);
        assert_eq!(map.block(&mut b, 8, (2, 1), (3, 3)), Some(expected));
        assert_eq!(b.pos, width);
    }
}
