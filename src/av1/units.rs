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

#[test]
fn reduced_still_requires_complete_dimensions_and_lossless_header() {
    // Reduced Main profile with four bits per dimension, mono and full range.
    let data = [24, 12, 254, 16, 208];
    for end in 0..data.len() {
        assert!(Sequence::parse(&data[..end]).is_none());
    }
    let s = Sequence::parse(&data).unwrap();
    assert_eq!((s.width, s.height, s.depth), (16, 9, 10));
    assert!(s.reduced && s.still && s.mono && s.full && s.filter_intra);
    assert_eq!(s.points, [(0, false)]);
    // No screen tools, default render size, uniform tile, q=0, no deltas.
    let payload = [0x10, 0x00, 0xab];
    let refs = Refs::default();
    for end in 0..16 {
        let mut b = Bits {
            end,
            ..Bits::new(&payload)
        };
        assert!(Header::parse(&mut b, &s, &refs, [0, 0]).is_none());
    }
    let mut b = Bits::new(&payload);
    let h = Header::parse(&mut b, &s, &refs, [0, 0]).unwrap();
    assert_eq!(h.render, [16, 9]);
    assert!(h.intra && h.resilient && h.show && h.all_coded_lossless);
    assert_eq!((h.refresh, h.mi_cols, h.mi_rows), (255, 4, 4));
    assert_eq!(b.get(8), Some(0xab));
}

#[test]
fn existing_frame_ends_before_frame_type_and_model_timing() {
    let s = Sequence {
        model: Some([4, 3, 2]),
        ..Sequence::default()
    };
    let mut b = Bits::new(&[0xd9]);
    let h = Header::parse(&mut b, &s, &Refs::default(), [1, 0]).unwrap();
    assert_eq!(h.show_existing, Some(5));
    assert_eq!(b.get(4), Some(9));
}

#[test]
fn tile_groups_require_order_and_bounded_sizes() {
    let mut pending = Pending {
        header: Header {
            tile_cols: vec![0, 16, 32],
            tile_rows: vec![0, 16],
            tile_bits: 1,
            tile_size_bytes: 1,
            ..Header::default()
        },
        tiles: vec![],
    };
    assert!(pending.group(&[0xe0, 2]).is_none());
    assert!(pending.group(&[0, 9, 1, 2]).is_none());
    assert_eq!(pending.group(&[0x80, 1]), Some(false));
    assert!(pending.group(&[0x80, 1]).is_none());
    assert_eq!(pending.group(&[0xe0, 2]), Some(true));
    assert_eq!(pending.tiles, [&[1][..], &[2][..]]);
}

#[test]
fn explicit_lengths_allow_eight_groups_but_never_truncate_to_u32() {
    let data = [0x32, 0x81, 128, 128, 128, 128, 128, 128, 0, 7, 9];
    let (obu, tail) = Obu::parse(&data).unwrap();
    assert_eq!(obu.payload, &[7]);
    assert_eq!(tail, &[9]);
    assert!(Obu::parse(&[0x32, 128, 128, 128, 128, 16]).is_none());
    assert!(Obu::parse(&[0x36, 1, 0]).is_none());
}

#[test]
fn separate_tiles_emit_the_same_task_as_a_frame_obu_only_on_completion() {
    let mut data = vec![0x0a, 5, 24, 12, 254, 16, 208, 0x1a, 2, 0x10, 0x00];
    let mut decoder = Decoder::default();
    let mut tasks = vec![];
    let mut enqueue = |bytes: &[u8], tasks: &mut Vec<Task>| {
        decoder.frames(bytes, &mut |t| {
            tasks.push(t);
            Some(())
        })
    };
    assert!(enqueue(&data, &mut tasks).is_none());
    assert!(tasks.is_empty());
    data.extend([0x22, 1, 0xab]);
    enqueue(&data, &mut tasks).unwrap();
    data.truncate(7);
    data.extend([0x32, 3, 0x10, 0x00, 0xab]);
    enqueue(&data, &mut tasks).unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].tiles, [vec![0xab]]);
    assert_eq!(tasks[0].tiles, tasks[1].tiles);
}
