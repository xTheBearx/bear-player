//! Exercise exact header order and reader boundaries independently of pixels.
use super::*;
use crate::{
    avc::{probe::Plan, read::unescape},
    bits::Writer,
};

fn payload(w: &mut Writer) -> Vec<u8> {
    let mut bytes = vec![];
    unescape(&w.unit(), &mut bytes);
    bytes
}

fn weighted_b() -> (Vec<u8>, Sps, Pps) {
    let (sps, mut pps) = Plan::default().parsed().unwrap();
    pps.bipred = 1;
    let mut w = Writer::default();
    w.ue(3).ue(6).ue(9).put(4, 8).put(4, 13);
    w.flag(true).flag(true).ue(0).ue(0);
    w.flag(true).ue(0).ue(2).ue(3).flag(false);
    w.ue(1).ue(2);
    w.flag(true).se(-2).se(3);
    w.flag(true).se(4).se(-5).se(6).se(7);
    w.flag(false).flag(false);
    w.flag(true).ue(3).ue(2).ue(4).ue(6).ue(5).ue(0);
    w.ue(1).se(-3).ue(2).se(-6).se(6);
    (payload(&mut w), sps, pps)
}

#[test]
fn list_edits_weights_and_memory_operations_stay_in_bitstream_order() {
    let (bytes, sps, pps) = weighted_b();
    let mut r = Reader::new(&bytes);
    assert_eq!(Header::set(&r), 9);
    assert_eq!(r.pos, 0);
    let h = Header::parse(&mut r, 0x41, (&sps, &pps), false).unwrap();
    assert_eq!(r.pos, r.end);
    assert_eq!((h.first, h.kind, h.number, h.lsb), (3, Kind::B, 8, 13));
    assert!(h.spatial);
    assert_eq!(h.active, [1, 1]);
    assert_eq!(h.edits, [vec![(0, 2)], vec![]]);
    assert_eq!(h.shift, [1, 2]);
    let weights = h.weights.unwrap();
    assert_eq!(weights[0][0], [(-2, 3), (4, -5), (6, 7)]);
    assert_eq!(weights[1][0], [(2, 0), (4, 0), (4, 0)]);
    assert_eq!(
        h.marks.unwrap(),
        [Mark::MakeLong(3, 4), Mark::CurrentLong(5)]
    );
    assert_eq!((h.model, h.qp, h.filter, h.offsets), (2, 23, 2, [-12, 12]));
}

#[test]
fn strict_mode_requires_the_entire_header_before_the_stop_bit() {
    let (bytes, sps, pps) = weighted_b();
    let full = Reader::new(&bytes);
    for end in 0..full.end {
        let mut r = Reader { end, ..full };
        assert!(
            Header::parse(&mut r, 0x41, (&sps, &pps), false).is_none(),
            "{end}"
        );
    }
}

#[test]
fn truncated_idr_can_identify_the_picture_but_cannot_decode_it() {
    let (sps, pps) = Plan::default().parsed().unwrap();
    let mut w = Writer::default();
    w.ue(0).ue(2).ue(0).put(4, 7).ue(3).put(4, 11);
    let short = payload(&mut w);
    let mut r = Reader::new(&short);
    let start = r;
    let h = Header::parse(&mut r, 0x65, (&sps, &pps), true).unwrap();
    assert_eq!((h.kind, h.idr_id, h.number, h.lsb), (Kind::I, 3, 7, 11));
    assert!(r.over());
    let mut strict = start;
    assert!(Header::parse(&mut strict, 0x65, (&sps, &pps), false).is_none());
}

#[test]
fn switching_field_omits_bottom_delta_and_preserves_following_data() {
    let (mut sps, mut pps) = Plan::default().parsed().unwrap();
    sps.frame_only = false;
    sps.poc_type = 1;
    pps.bottom_delta = true;
    pps.cabac = false;
    let mut w = Writer::default();
    w.ue(0).ue(3).ue(0).put(4, 5).flag(true).flag(true).se(-2);
    w.flag(false).flag(false).se(1).flag(true).se(-1).ue(1);
    w.put(5, 19);
    let data = payload(&mut w);
    let mut r = Reader::new(&data);
    let h = Header::parse(&mut r, 2, (&sps, &pps), false).unwrap();
    assert!(h.switching && h.partitioned);
    assert_eq!((h.side, h.delta, h.qp, h.qs), (2, [-2, 0], 27, 25));
    assert_eq!(r.get(5), 19);
    assert_eq!(r.pos, r.end);
}
