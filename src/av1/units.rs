//! Verify AV1 unit lengths, extension headers and raw stream framing.

use super::*;

#[test]
fn packet_bounds_and_layer_ids() {
    let (first, rest) = Obu::parse(&[0x12, 0, 0x36, 0x68, 0x81, 0, 5]).unwrap();
    assert_eq!(first.kind, 2);
    let (second, rest) = Obu::parse(rest).unwrap();
    assert_eq!(
        (second.kind, second.temporal_id, second.spatial_id),
        (6, 3, 1)
    );
    assert_eq!(second.payload, &[5]);
    assert!(rest.is_empty());
    assert!(Obu::parse(&[0x32, 2, 1]).is_none());
    let too_long = [0x32, 128, 128, 128, 128, 128, 128, 128, 128, 0];
    assert!(Obu::parse(&too_long).is_none());
}
#[test]
fn units_of_both_raw_formats() {
    // Two temporal units holding a delimiter and a padding unit.
    let plain = [0x12, 0, 0x7a, 1, 128, 0x12, 0, 0x7a, 2, 1, 128];
    assert_eq!(units(&plain).unwrap(), [0..5, 5..11]);
    assert_eq!(units(&plain[..10]).unwrap(), [0..5, 5..7]);
    let sized = [6, 5, 1, 0x10, 2, 0x78, 128, 7, 6, 1, 0x10, 3, 0x78, 1, 128];
    assert_eq!(units(&sized).unwrap(), [0..7, 7..15]);
    let truncated = units(&sized[..14]).unwrap();
    assert_eq!(truncated.len(), 1);
    assert_eq!(truncated[0], 0..7);
    assert_eq!(split(&sized[..7]).unwrap().len(), 2);
    assert_eq!(key(&sized[..7]), Some(false));
    assert!(units(&[1, 2, 3]).is_none());
    assert!(units(&[]).is_none());
}
