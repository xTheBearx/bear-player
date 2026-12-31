//! Layer III granule boundaries, intensity scalefactors and reservoir fallback.
use super::*;

#[test]
fn mixed_low_rate_intensity_marks_missing_positions() {
    let side = Info {
        sc: 358,
        kind: 2,
        mixed: true,
        ..Info::default()
    };
    let mut bits = Bits::new(&[255; 20]);
    // Six 4-bit long values and twenty-seven 5-bit short values.
    bits.end = 159;
    let mut scales = Scales::default();
    let spectrum = side.spectral(&mut bits, 3, &mut scales, (0, true)).unwrap();
    assert_eq!(bits.pos, 159);
    assert_eq!(&scales.long[..6], &[NOWHERE; 6]);
    assert_eq!(&scales.short[3..12], &[[NOWHERE; 3]; 9]);
    assert_eq!(scales.short[12], [0; 3]);
    assert_eq!(spectrum, [0.; 576]);
}

#[test]
fn incomplete_pair_preserves_first_signed_coefficient() {
    let side = Info {
        pairs: 1,
        books: [1; 3],
        split: [36, 576],
        quad: 15,
        ..Info::default()
    };
    // Book 1's 000 pair is (1, 1), but only the first sign fits.
    let mut bits = Bits::new(&[0x10]);
    bits.end = 4;
    let spectrum = side
        .spectral(&mut bits, 0, &mut Scales::default(), (0, false))
        .unwrap();
    assert_eq!(spectrum[0], -1.);
    assert_eq!(spectrum[1], 0.);
}

#[test]
fn frame_with_missing_reservoir_is_silent_and_retains_tail() {
    let mut frame = vec![255, 0xfb, 0x90, 0xc0, 0x80];
    frame.resize(21, 0);
    frame.extend([0xa5; 520]);
    let mut decoder = Decoder::default();
    let mut out = crate::surround::Pcm::default();
    decoder.frame(&frame, &mut out).unwrap();
    assert_eq!(decoder.reservoir.as_slice(), &[0xa5; 511]);
    assert_eq!(out.len(), 1152);
    assert!(out.iter().all(|&pair| pair == [0.; 2]));
}

#[test]
fn header_without_a_channel_mode_is_incomplete() {
    let frame = [255, 0xfb, 0x90];
    assert!(gapless(&frame).is_none());
    assert!(
        Decoder::default()
            .frame(&frame, &mut crate::surround::Pcm::default())
            .is_none()
    );
}
