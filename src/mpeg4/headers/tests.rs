//! Check layer and picture parsing, including state on incomplete bitstreams.
use super::*;

// 320x240 Simple profile, 25 ticks/s, custom intra matrix ending with a zero.
const LAYER: [u8; 13] = [0, 136, 64, 6, 104, 80, 32, 240, 166, 14, 18, 0, 160];

#[test]
fn layer_clock_matrices_and_partition_flags() {
    for end in 0..101 {
        let mut b = Bits {
            end,
            ..Bits::new(&LAYER)
        };
        assert!(Stream::default().layer(&mut b).is_none(), "end {end}");
    }
    let mut b = Bits::new(&LAYER);
    let mut s = Stream::default();
    s.layer(&mut b).unwrap();
    assert_eq!(b.pos, 101);
    assert_eq!(s.size, [320, 240]);
    assert_eq!(s.aspect, (12, 11));
    assert_eq!(s.rate, [25, 1]);
    assert!(s.ready && s.low_delay && s.tools.resync && s.tools.partitioned && !s.tools.reversible);
    let [intra, inter] = *s.tools.matrices.unwrap();
    assert_eq!(intra[0], 7);
    assert!(intra[1..].iter().all(|&v| v == 9));
    assert_eq!(inter, INTER_MATRIX);
}

#[test]
fn b_picture_preserves_reference_clock_and_reads_both_codes() {
    let mut s = Stream::default();
    s.layer(&mut Bits::new(&LAYER)).unwrap();
    let mut b = Bits::new(&[17, 232, 224]);
    let Header::Picture(i) = s.picture(&mut b).unwrap() else {
        panic!()
    };
    assert_eq!(
        (b.pos, i.kind, i.dc_limit, i.quant, i.time),
        (19, Kind::I, 15, 7, 3)
    );
    let mut b = Bits::new(&[145, 103, 9, 128]);
    let Header::Picture(v) = s.picture(&mut b).unwrap() else {
        panic!()
    };
    assert_eq!((b.pos, v.kind, v.codes, v.quant), (25, Kind::B, [2, 3], 24));
    assert_eq!((v.times, v.time, s.time, s.pictures), ([3, 2], 2, 3, 2));
    assert!(!s.low_delay);
}

#[test]
fn no_warp_points_yield_identity_without_consuming_data() {
    for accuracy in 0..=3 {
        let mut b = Bits::new(&[]);
        let stream = Stream {
            size: [37, 81],
            tools: Tools {
                accuracy,
                ..Tools::default()
            },
            ..Stream::default()
        };
        let warp = stream.trajectory(&mut b).unwrap();
        let step = 2 << accuracy;
        assert_eq!(warp.points, 1);
        assert_eq!(warp.delta, [[step, 0], [0, step]]);
        assert_eq!(warp.offset, [[0; 2]; 2]);
        assert_eq!(b.pos, 0);
    }
}

#[test]
fn user_data_switches_from_divx_to_xvid_without_dropping_packed_state() {
    let mut s = Stream::default();
    let mut b = Bits::new(b"DivX501Build20020416p\x00\x00\x01");
    s.user(&mut b);
    s.find_bugs();
    assert!(s.encoder.packed && s.bugs.direct_blocks && s.bugs.half_chroma);
    assert_eq!(s.padding_score, 1 << 30);
    s.user(&mut Bits::new(b"XviD12"));
    s.find_bugs();
    assert_eq!(s.encoder.divx, None);
    assert!(s.encoder.packed && s.bugs.edge && s.bugs.wide_dc && !s.bugs.half_chroma);
    assert!(matches!(s.read(&mut Bits::new(&[1])), Some(Header::Empty)));
}
