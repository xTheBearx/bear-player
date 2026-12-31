//! Rebuild media indexes and reject noise without leaving partial files.

use super::*;

fn automatic() -> RepairOptions<'static> {
    RepairOptions::automatic(Default::default(), &|_| ())
}

#[test]
fn sound_gets_a_new_index() {
    use crate::Media;
    let file = crate::codec_tests::fixture(include_str!("../../tests/fixtures/ps.m4a.b64"));
    let folder = tempfile::tempdir().unwrap();
    let [healthy, damaged, out] =
        ["healthy.m4a", "damaged.m4a", "out.m4a"].map(|n| folder.path().join(n));
    std::fs::write(&healthy, &file).unwrap();
    // Only the media data is left, without its size.
    let place = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
    let size = number(&file[place..place + 4]) as usize;
    let mut data = file[place..place + size].to_vec();
    data[..4].fill(0);
    std::fs::write(&damaged, &data).unwrap();
    assert!(Media::playback(&damaged).is_err());
    let text = repair(&damaged, Some(&healthy), &out, automatic())
        .unwrap()
        .1;
    assert!(text.starts_with("Repaired 0:0"), "{text}");
    assert!(repair(&damaged, Some(&healthy), &out, automatic()).is_err());
    let load = |p: &Path| {
        let mut input = open(p).unwrap();
        let t = mp4::model(&mut input).unwrap().1.remove(0).0;
        let list = t.packets.iter();
        list.map(|p| t.data(&mut input, p).unwrap())
            .collect::<Vec<_>>()
    };
    let (old, new) = (load(&healthy), load(&out));
    assert!(!old.is_empty() && old == new, "{} {}", old.len(), new.len());
}
/// Bytes without a pattern.
fn noise(n: usize) -> Vec<u8> {
    let mut v = 0x2545_f491_4f6c_dd1du64;
    let next = |_| {
        v ^= v << 13;
        v ^= v >> 7;
        v ^= v << 17;
        (v >> 24) as u8
    };
    (0..n).map(next).collect()
}
fn without_index(file: &[u8]) -> Vec<u8> {
    let place = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
    let size = number(&file[place..place + 4]) as usize;
    // Noise, zeros and then the pictures without their settings.
    let mut data = noise(300_000);
    data.extend(vec![0; 200_000]);
    data.extend(&file[place + 8..place + size]);
    data.extend(noise(50_000));
    data
}

fn damaged_recordings() -> [(Codec, &'static str); 2] {
    [
        (
            Codec::Avc,
            include_str!("../../tests/fixtures/lost-h264.mp4.b64"),
        ),
        (
            Codec::Hevc,
            include_str!("../../tests/fixtures/lost-hevc.mp4.b64"),
        ),
    ]
}
#[test]
fn pictures_are_found_behind_damage() {
    for (codec, text) in damaged_recordings() {
        let file = crate::codec_tests::fixture(text);
        let folder = tempfile::tempdir().unwrap();
        let [damaged, out] = ["damaged.bin", "out.mp4"].map(|n| folder.path().join(n));
        let data = without_index(&file);
        std::fs::write(&damaged, &data).unwrap();
        let (_, text) = repair(&damaged, None, &out, automatic()).unwrap();
        assert!(
            text.contains("320 × 180 without sound, with guessed"),
            "{text}"
        );
        let mut input = open(&out).unwrap();
        let t = mp4::model(&mut input).unwrap().1.remove(0).0;
        assert_eq!((t.codec, t.packets.len()), (codec, 15));
        // Nothing is written if the repair is cancelled.
        let stop = Arc::new(AtomicBool::new(true));
        let other = folder.path().join("other.mp4");
        assert!(
            repair(
                &damaged,
                None,
                &other,
                RepairOptions::automatic(stop, &|_| ())
            )
            .is_err()
        );
        assert!(!other.exists());
    }
}
#[test]
fn noise_is_not_repaired() {
    let folder = tempfile::tempdir().unwrap();
    let [damaged, out] = ["damaged.mp4", "out.mp4"].map(|n| folder.path().join(n));
    std::fs::write(&damaged, noise(2_000_000)).unwrap();
    assert!(repair(&damaged, None, &out, automatic()).is_err());
    assert!(!out.exists() && !out.with_extension("mkv").exists());
}
