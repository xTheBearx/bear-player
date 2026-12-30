// Recover synthetic x265 slices with the metadata and index removed.
use super::{Bench, Plan, ROOM, Sample, Unit, checked, profile};
use crate::codec_tests::fixture;
use crate::demux::Codec;
use crate::repair::{guess, sample};

// The first stream uses serial rows. The second has wavefront entry points.
const CLIPS: [&str; 2] = [
    include_str!("../../../../tests/fixtures/ultrafast-8.hevc.b64"),
    include_str!("../../../../tests/fixtures/ultrafast-10.hevc.b64"),
];

fn slices(text: &str) -> Sample {
    let bytes = fixture(text);
    let units = crate::hevc::units(&bytes)
        .filter(|unit| unit.len() > 2 && unit[0] >> 1 < 32)
        .map(<[u8]>::to_vec);
    Sample::of(&Codec::Hevc, units)
}

#[test]
fn restores_all_six_frames_and_the_visible_height() {
    for text in CLIPS {
        let samples = [slices(text)];
        let clip = &samples[0];
        assert!(clip.sets.is_empty() && clip.notes.is_empty());
        assert_eq!(clip.units.len(), 6);
        let found = guess::video(&Codec::Hevc, &samples, &[], &|_| ()).unwrap();
        assert!(found.origin.contains("inferred x265"));
        let area = sample::area(&Codec::Hevc, &found.sets[1]);
        assert_eq!(area, Some([320, 180]));
        assert_eq!(clip.longest(&found.track().unwrap()), 6);
    }
}

#[test]
fn requires_the_right_size_and_a_complete_key_picture() {
    let clip = slices(CLIPS[0]);
    let bytes = &clip.units[0].data;
    let key = Unit::new(bytes).unwrap();
    let cut = Unit::new(&bytes[..bytes.len() / 2]).unwrap();
    let mut bench = Bench::new(ROOM);
    let serial = |size| profile(&Plan::default(), size, false, 8);
    let mut check = |u: &[Unit], size| checked(&mut bench, u, serial(size));
    let all = [key];
    assert!(check(&all, [320, 240]).is_none());
    assert!(check(&[cut], [320, 180]).is_none());
    assert!(check(&all, [320, 180]).is_some());
}

#[test]
fn no_slices_means_no_parameter_sets() {
    let samples = [Sample::default()];
    assert!(guess::video(&Codec::Hevc, &samples, &[], &|_| ()).is_none());
}

#[test]
fn later_keys_can_supply_settings_when_the_first_is_damaged() {
    let mut clip = slices(CLIPS[0]);
    let key = clip.units[0].data.clone();
    let cut = key[..key.len() / 2].to_vec();
    clip.units.insert(0, sample::Unit { data: key });
    clip.units.insert(0, sample::Unit { data: cut });
    let found = guess::video(&Codec::Hevc, &[clip], &[], &|_| ()).unwrap();
    assert!(found.origin.contains("inferred x265"));
    assert_eq!(sample::area(&Codec::Hevc, &found.sets[1]), Some([320, 180]));
}

#[test]
fn repeated_fragments_cannot_outvote_an_intact_recording() {
    let clip = slices(CLIPS[0]);
    let read = |u: &sample::Unit| Unit::new(&u.data).unwrap();
    let mut units: Vec<_> = clip.units.iter().map(read).collect();
    let mut bench = Bench::new(ROOM);
    let mut verify = |data: &[Unit]| {
        let plan = profile(&Plan::default(), [320, 180], false, 8);
        checked(&mut bench, data, plan)
    };
    assert!(verify(&units).is_some());
    units.extend(clip.units.iter().skip(1).map(read));
    assert!(verify(&units).is_none());
    // Replaying a whole group with a new IDR legitimately resets the count.
    units.truncate(6);
    units.extend(clip.units.iter().map(read));
    assert!(verify(&units).is_some());
}
