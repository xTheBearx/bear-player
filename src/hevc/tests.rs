//! HEVC packet boundaries, state transitions and canvas geometry.
use super::*;

fn configuration(size: u8) -> Vec<u8> {
    let plan = probe::Plan {
        size: [128, 96],
        crop: [2, 4],
        depth: 10,
        ..Default::default()
    };
    let mut record = vec![0; 23];
    record[21] = size - 1;
    record[22] = 3;
    for unit in plan.sets() {
        record.extend([unit[0] >> 1, 0, 1]);
        record.extend((unit.len() as u16).to_be_bytes());
        record.extend(unit);
    }
    record
}

#[test]
fn configuration_requires_whole_arrays_and_keeps_cropped_dimensions() {
    let mut media = Media::default();
    let record = configuration(4);
    for end in 0..record.len() {
        assert!(
            Decoder::default()
                .config(&mut media, &record[..end])
                .is_none()
        );
    }
    for size in 1..=4 {
        let mut d = Decoder::default();
        assert_eq!(
            d.config(&mut media, &configuration(size)),
            Some(size as usize)
        );
        assert_eq!(d.shape().unwrap().0, [126, 92]);
        d.reset();
        assert_eq!(d.active(0).unwrap().0.depth, [10, 10]);
    }
}

#[test]
fn scan_distinguishes_layer_boundaries_from_continuations() {
    let mut d = Decoder {
        fresh: false,
        prev: 7,
        poc: 9,
        ..Default::default()
    };
    let continuation = d.scan(&[2, 1, 0]).unwrap();
    assert_eq!(continuation.poc, 9);
    assert!(
        !continuation.start && !continuation.key && !continuation.fresh && !continuation.hidden
    );
    assert!(d.scan(&[72, 9]).is_none());
    assert!(!d.fresh);
    assert!(d.scan(&[72, 1]).is_none());
    assert!(d.fresh);
    assert!(d.scan(&[38, 1, 128]).is_none());
    assert_eq!((d.prev, d.poc), (7, 9));
}

#[test]
fn truncated_nal_prefix_refuses_collection_and_records_damage() {
    for recovery in [false, true] {
        let mut media = Media {
            recovery,
            ..Default::default()
        };
        let mut d = Decoder {
            mode: Mode::Collect(None),
            ..Default::default()
        };
        assert!(d.packet(&mut media, &[0, 5, 72, 1], 2).is_none());
        assert!(d.damaged);
        assert!(matches!(d.mode, Mode::Refuse));
        assert!(media.frames.is_empty());
    }
}

#[test]
fn picture_count_half_cycle_and_signed_overflow() {
    assert_eq!(Slice::poc(0, 4, 8), Some(16));
    assert_eq!(Slice::poc(8, 4, 0), Some(8));
    assert_eq!(Slice::poc(9, 4, 0), Some(-7));
    assert_eq!(Slice::poc(0, 4, i32::MAX), None);
    assert_eq!(Slice::poc(15, 4, i32::MIN), None);
}

#[test]
fn canvas_mark_uses_independent_horizontal_and_vertical_bits() {
    let s = Sequence {
        w: 16,
        h: 16,
        ctb: 4,
        ..Default::default()
    };
    let mut canvas = Canvas::new(&s, 0, &Shop::default());
    canvas.equip(Side::default());
    canvas.mark([4, 4, 8, 4], Canvas::UNITS);
    canvas.mark([4, 4, 4, 8], Canvas::PARTS);
    assert_eq!(&canvas.info[4..12], &[0, 15, 2, 0, 0, 4, 0, 0]);
}
