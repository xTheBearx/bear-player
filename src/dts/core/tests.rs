//! Check channel layouts and extension synchronization.

use super::*;

// One mono core frame with eight 32-sample blocks.
fn mono() -> Core {
    let header = Header::read(&mut Bits::new(&[
        0x7f, 0xfe, 0x80, 0x1, 0x7c, 0x1c, 0x5, 0xf0, 0x34, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    ]))
    .unwrap();
    Core {
        header: Some(header),
        subframes: 1,
        parts: [1; 16],
        ..Core::default()
    }
}
#[test]
fn channel_set_requires_matching_layout_and_known_scale_book() {
    let mut core = mono();
    assert!(core.set(&mut Bits::new(&[2]), Part::Core).is_none());
    let mut bad = [0; 16];
    bad[2] = 0x03;
    bad[3] = 0x80;
    assert!(core.set(&mut Bits::new(&bad), Part::Core).is_none());
    let mut core = mono();
    assert_eq!(core.set(&mut Bits::new(&[0; 16]), Part::Core), Some(0));
    assert_eq!(core.channels[0].bands, 2);
}
#[test]
fn x96_empty_upper_bands_still_require_a_complete_sync_word() {
    let bytes = [0x3e, 0, 0, 0x0f, 0xff, 0xf0];
    for end in 0..=44 {
        let mut core = mono();
        let mut b = Bits::new(&bytes);
        b.end = end;
        assert_eq!(core.wide(&mut b, 8, None, 1).is_some(), end == 44);
    }
}

#[test]
fn failed_extension_restores_core_channels_and_keeps_their_samples() {
    let mut core = mono();
    core.channels.push(Channel::default());
    core.own = 1;
    core.field.band(0, 0)[PAST] = 17;
    core.channels.push(Channel::default());
    core.more = Some(More::default());
    core.rear = true;
    core.extend(&[], Some(&[]), Some(&[]), Some(Some(&[])));
    assert_eq!(core.channels.len(), 1);
    assert_eq!(core.extensions(), (false, false));
    assert!(!core.xbr);
    assert_eq!(core.field.value(0, 0, 0), 17);
}

#[test]
fn restoring_a_residual_adds_to_the_previous_sample() {
    let x = [-1, 0, 1, -1, 0, 1, 0, 0];
    let mut samples = [7; 8];
    restore::<true>(&x, 1 << 22, 1, &mut samples);
    assert_eq!(samples, x.map(|n| n + 7));
    restore::<false>(&x, 1 << 22, 1, &mut samples);
    assert_eq!(samples, x);
}
