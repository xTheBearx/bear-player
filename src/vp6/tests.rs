//! VP6 playback, framing and damaged packet checks.

use super::*;

fn packet(version: u8, apart: u8, i: u8, byte: impl FnMut() -> u8) -> Vec<u8> {
    let key = i.is_multiple_of(8);
    let mut data = vec![apart | (i % 64) << 1 | if key { 0 } else { 128 }];
    if key {
        data.push(version << 3 | 2)
    }
    if apart == 1 {
        data.extend([0, 60])
    }
    if key {
        data.extend([2, 3, 2, 3])
    }
    data.extend(std::iter::repeat_with(byte).take(400));

    data
}

/// Key pictures and others of random data, which mostly decode.
#[test]
fn random_data_gives_pictures() {
    let mut seed = 3u32;
    let mut byte = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as u8
    };
    for version in [6, 7, 8] {
        for apart in [0, 1] {
            let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
            let mut m = Media::default();
            // Nothing can start with a picture that refers to another.
            assert!(d.packet(&mut m, &[128, 1, 2, 3, 4]).is_none());
            for i in 0..40u8 {
                let data = packet(version, apart, i, &mut byte);
                d.packet(&mut m, &data).unwrap();
                assert_eq!(m.frames.len(), i as usize + 1);
            }
            assert_eq!((m.w, m.h), (40, 30));
            d.reset();
            assert!(d.packet(&mut m, &[128; 90]).is_none());
        }
    }
}
#[test]
fn size_changes_between_key_pictures() {
    let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
    let mut m = Media::default();
    for (rows, cols) in [(2, 3), (5, 7), (5, 7), (1, 1), (9, 2), (9, 2)] {
        let mut data = vec![20, 8 << 3 | 2, rows, cols, rows, cols];
        data.extend((0..400).map(|i| (i * 37 % 251) as u8));
        let _ = d.packet(&mut m, &data);
        data[0] |= 128;
        let _ = d.packet(&mut m, &data);
    }
}
#[test]
fn codes_follow_the_models() {
    // Even odds split the eleven tokens as their tree does.
    let code = Code::new(&[128; 11], &SPLIT);
    let mut lengths = [0; 12];
    for v in 0..1u32 << 12 {
        let bits = (v << 20).to_be_bytes();
        let mut b = Bits::new(&bits);
        let token = code.read(&mut b).unwrap();
        lengths[token] = b.pos
    }
    let total: f64 = lengths.iter().map(|&n| 0.5f64.powi(n as i32)).sum();
    assert_eq!(total, 1.);
}

#[test]
fn version_controls_scan_reach_without_reordering_ties() {
    let mut bands = [1; 64];
    bands[3] = 0;
    let early = Order::new(&bands, 6);
    let later = Order::new(&bands, 7);
    assert_eq!(&early.place[..5], &[0, 2, 8, 1, 9]);
    assert_eq!(early.place, later.place);
    assert_eq!(&early.reach[..5], &[0, 3, 3, 3, 4]);
    assert_eq!(&later.reach[..5], &[1, 4, 4, 4, 5]);
    assert_eq!(&early.reach[63..], &[63, 63]);
    assert_eq!(&later.reach[63..], &[64, 64]);
}

#[test]
fn block_repetition_counts_consume_exact_widths() {
    for (prefix, width, value) in [
        (0x00, 2, 0),
        (0x40, 2, 1),
        (0xb0, 4, 5),
        (0xd8, 5, 9),
        (0xff, 9, 73),
    ] {
        let bytes = [prefix, 0xff];
        let mut bits = Bits::new(&bytes);
        assert_eq!(count(&mut bits), Some(value));
        assert_eq!(bits.pos, width);
        let mut short = Bits::new(&bytes);
        short.end = width - 1;
        assert_eq!(count(&mut short), None);
    }
}

#[test]
fn motion_candidates_skip_duplicates_and_distinguish_references() {
    let mut d = Decoder::new(Form::Flash, [48, 48], &[]);
    (d.cols, d.rows) = (3, 3);
    d.motion = vec![(STILL, [0, 0]); 9];
    let near = [2, -5];
    let far = [-7, 11];
    d.motion[1] = (DELTA, near);
    d.motion[3] = (DELTA, near);
    d.motion[0] = (GOLDEN_DELTA, near);
    d.motion[2] = (FIRST, far);
    assert_eq!(d.candidates([1, 1], 1), ([near, far], 0, true));
    assert_eq!(d.candidates([1, 1], 2), ([near, [0, 0]], 2, false));
    assert_eq!(d.candidates([0, 0], 1), ([[0, 0]; 2], 1, false));
}

#[test]
fn each_type_set_preserves_order_and_pair_weights() {
    let weighted = TYPE_SETS.map(|set| {
        set.as_flattened()
            .as_flattened()
            .iter()
            .enumerate()
            .map(|(i, &value)| (i + 1) * usize::from(value))
            .sum::<usize>()
    });
    let first = [12183, 18946, 21219, 17282, 17527, 17861, 18406, 16662];
    let last = [19808, 18624, 19014, 17498, 17934, 17845, 18683, 15849];
    assert_eq!(&weighted[..8], &first);
    assert_eq!(&weighted[8..], &last);
}

#[test]
fn dc_only_transform_preserves_row_padding_and_clamps_prediction() {
    let mut block = [0; 64];
    block[0] = 1024;
    let mut plane = [240; 8 * 10];
    dsp::inverse(&mut plane, 10, &block, 1, false);
    for row in plane.as_chunks::<10>().0 {
        assert_eq!(&row[..8], &[255; 8]);
        assert_eq!(&row[8..], &[240; 2]);
    }
    dsp::inverse(&mut plane, 10, &block, 1, true);
    for row in plane.as_chunks::<10>().0 {
        assert_eq!(&row[..8], &[160; 8]);
        assert_eq!(&row[8..], &[240; 2]);
    }
}

#[test]
fn missing_huffman_payload_reuses_the_entire_reference() {
    let mut d = Decoder::new(Form::Flash, [32, 16], &[]);
    (d.cols, d.rows) = (2, 1);
    d.motion = vec![(DELTA, [8, 16]); 2];
    d.above = vec![[NOTHING; 4]; 2];
    let mut old = Frame::new(2, 1);
    for (i, v) in old.planes[0].iter_mut().enumerate() {
        *v = i as u8;
    }
    old.planes[1].fill(94);
    old.planes[2].fill(156);
    d.last = Some(Arc::new(old.clone()));
    let codes = Box::new(Codes::new(&d.models));
    let source = Source::Huffman(Bits::new(&[]), codes);
    d.frame(Reader::new(&[0; 128]), source, false, 0);
    assert_eq!(d.motion, [(STILL, [0; 2]); 2]);
    assert_eq!(d.last.as_ref().unwrap().planes, old.planes);
}
