//! AC-3 allocation, coupling and E-AC-3 metadata boundary cases.
use super::*;

#[test]
fn coupled_stereo_reuses_signed_coordinates_until_strategy_changes() {
    // Both channels join all three bands. Invert the right coordinate.
    let mut b = Bits::new(&[0xf8, 0x07, 0, 0x20, 0x04]);
    let mut f = Frame::new(2, false, 0);
    f.coupling(&mut b).unwrap();
    assert_eq!(b.pos, 38);
    assert_eq!(f.bands, [37]);
    assert_eq!((f.ch[0].lo, f.ch[0].end), (37, 73));
    assert_eq!((f.coords[0][0], f.coords[1][0]), (4., -4.));
    let mut reuse = Bits::new(&[0]);
    f.coupling(&mut reuse).unwrap();
    assert_eq!(reuse.pos, 3);
    assert_eq!(f.coords[1][0], -4.);
    f.coupling(&mut Bits::new(&[0x80])).unwrap();
    assert!(f.bands.is_empty());
    assert!(!f.phase);
}

#[test]
fn enhanced_coupling_accounts_for_reserved_bits_and_six_bin_low_bands() {
    let mut data = [0; 17];
    data[0] = 0x80;
    for end in 0..=136 {
        let mut f = Frame::new(2, false, 0);
        f.e.active = true;
        f.e.change[0] = true;
        f.e.coupled[0] = true;
        let mut b = Bits::new(&data);
        b.end = end;
        assert_eq!(f.coupling(&mut b).is_some(), end == 136);
        if end == 136 {
            assert_eq!(f.bands, [13, 19, 25, 31, 37, 49, 61]);
            assert_eq!(f.ch[0].end, 73);
            assert_eq!(f.coords[1][6], 1.);
        }
    }
}

#[test]
fn extension_gains_can_be_reused_and_disabled() {
    let mut extension = spectral::Extension::default();
    let mut b = Bits::new(&[0x80, 0, 0, 0, 0]);
    extension.read(&mut b, true, 1).unwrap();
    assert_eq!(b.pos, 35);
    assert_eq!(extension.start, 49);
    assert!(extension.uses(0));
    extension.read(&mut b, false, 1).unwrap();
    assert_eq!(b.pos, 37);
    extension.read(&mut Bits::new(&[0x80]), false, 1).unwrap();
    assert_eq!(extension.start, 0);
    assert!(!extension.uses(0));
    assert!(
        extension
            .read(&mut Bits::new(&[0xe0, 0]), true, 1)
            .is_none()
    );
}

#[test]
fn reserved_enhanced_snr_is_rejected_before_decoding_blocks() {
    let mut b = Bits::new(&[0, 0, 0, 0, 2, 0, 1, 0x80]);
    let mut decoder = Decoder::default();
    let mut out = vec![];
    assert!(decoder.enhanced(&mut b, &mut out).is_none());
    assert_eq!(b.pos, 58);
    assert!(out.is_empty());
}

#[test]
fn allocation_respects_partial_band_limits_and_silent_offset() {
    let mut c = Channel {
        lo: 30,
        end: 33,
        bap: [16; 256],
        ..Channel::default()
    };
    let mut alloc = Allocation::default();
    alloc.assign(&mut c).unwrap();
    assert_eq!(c.bap[29], 16);
    assert_eq!(c.bap[33], 16);
    assert!(c.bap[30..33].iter().all(|&v| v <= 15));
    alloc.snr = -960;
    alloc.assign(&mut c).unwrap();
    assert_eq!(c.bap, [0; 256]);
    c.end = 254;
    assert!(alloc.assign(&mut c).is_none());
}
