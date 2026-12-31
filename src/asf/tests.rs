//! Check compressed payloads and fragmented object boundaries.

use super::*;
fn parser() -> Parser {
    Parser::new(1, vec![], false)
}
#[test]
fn compressed_subpayloads() {
    let mut p = parser();
    let b = [
        0, 0x55, 0, 0, 0, 0, 0, 0, 1, 0, 10, 1, 20, 2, 9, 8, 3, 7, 6, 5,
    ];
    p.packet(1 << 34, &b).unwrap();
    assert_eq!(
        p.track.entries,
        [(0, (1 << 34) + 14, 0), (2, (1 << 34) + 17, 0)]
    );
    assert_eq!(p.track.length, 5);
    assert!(parser().packet(0, &b[..19]).is_none());
}
#[test]
fn fragmented_object_requires_contiguous_offsets() {
    let mut p = parser();
    let mut b = [
        0, 0x55, 0, 0, 0, 0, 0, 0, 1, 0, 0, 8, 4, 0, 0, 0, 0, 0, 0, 0, 1, 2,
    ];
    p.packet(0, &b).unwrap();
    assert_eq!(p.remaining, 2);
    b[10] = 1;
    assert!(p.packet(22, &b).is_none());
    b[10] = 2;
    p.packet(22, &b).unwrap();
    assert_eq!(p.remaining, 0);
}

#[test]
fn multiplexed_seek_skips_unrelated_stream_before_compressed_object() {
    let mut p = parser();
    p.waiting = true;
    let packet = [
        1, 0x55, 0, 0, 0, 0, 0, 0, 0x42, 2, 0, 0, 0, 2, 10, 20, 1, 0, 10, 1, 20, 3, 2, 99, 100,
    ];
    p.packet(1000, &packet).unwrap();
    assert!(!p.waiting);
    assert_eq!(p.first_ms, Some(10));
    assert_eq!(p.track.entries, [(0, 1023, 0)]);
    for n in 0..packet.len() {
        assert!(parser().packet(0, &packet[..n]).is_none());
    }
}
