//! HuffYUV legacy header, planar layout and code table regressions.

use super::*;

#[test]
fn packed_header_uses_bitmap_mode_and_height() {
    let rgb = Decoder::new(&[], 27, 289).unwrap();
    assert!(rgb.fields && rgb.decorrelate && rgb.rgb);
    assert!(rgb.guess == Guess::Plane);
    assert!(rgb.order == Order::Pixels(false));
    let small = Decoder::new(&[], 12, 288).unwrap();
    assert!(!small.fields && !small.rgb);
    assert!(small.order == Order::Mixed(true));
    assert_eq!(small.shift, [1, 1]);
    assert!(Decoder::new(&[], 8, 288).is_none());
}

#[test]
fn planar_header_declares_four_tables_and_overrides_field_default() {
    let mut header = vec![0x42, 0x75, 0x65, 1];
    // A run of 255 eight-bit codes and one more code per plane.
    for _ in 0..4 {
        header.extend([8, 255, 40]);
    }
    let d = Decoder::new(&header, 16, 480).unwrap();
    assert!(!d.fields && d.fresh && d.alpha && d.chroma && !d.rgb);
    assert!(d.order == Order::Planes && d.guess == Guess::Median);
    assert_eq!(d.shift, [1, 1]);
    assert_eq!(d.codes.len(), 4);
    for end in 4..header.len() {
        assert!(Decoder::new(&header[..end], 16, 480).is_none());
    }
    header[1] = 0x73;
    assert!(Decoder::new(&header, 16, 480).is_none());
}

#[test]
fn table_run_and_symbol_boundaries_reject_short_buffers() {
    assert!(Codes::read(&mut Bits::new(&[8, 0]), 256).is_none());
    assert!(Codes::read(&mut Bits::new(&[8, 255, 72]), 256).is_none());
    let codes = Codes::read(&mut Bits::new(&[8, 255, 40]), 256).unwrap();
    let mut bits = Bits::new(&[1, 255, 42]);
    assert_eq!(codes.next(&mut bits), Some(1));
    assert_eq!(codes.next(&mut bits), Some(255));
    assert_eq!(codes.next(&mut bits), Some(42));
    assert_eq!(codes.next(&mut bits), None);
}

#[test]
fn interlaced_median_changes_chroma_cadence_after_both_fields() {
    let state = Mixed {
        step: 2,
        guess: Guess::Median,
        left: [0; 3],
        corner: [0; 3],
    };
    assert_eq!(
        (0..9).filter(|&y| state.chroma_row(y)).collect::<Vec<_>>(),
        [0, 1, 2, 6, 8]
    );
}
#[test]
fn first_pixel_consumes_transparency_on_the_declared_side() {
    let bytes = [1, 2, 3, 4, 5];
    for (alpha, expected) in [(false, [2, 3, 1]), (true, [3, 4, 2])] {
        let mut bits = Bits::new(&bytes);
        assert_eq!(seed_pixel(&mut bits, alpha), Some(expected));
        assert_eq!(bits.read(8), Some(5));
    }
}
