//! FFV1 Golomb runs, context resets and checked slice recovery.
use super::*;

fn mono() -> Setup {
    Setup {
        version: 0,
        micro: 0,
        golomb: true,
        steps: Steps::new(&[0; 256]),
        rgb: false,
        depth: 8,
        chroma: false,
        shift: [0, 0],
        alpha: false,
        grid: [1, 1],
        sets: vec![Set {
            tables: Box::new([[0; 256]; 5]),
            first: vec![[128; 32]],
        }],
        checked: false,
    }
}

#[test]
fn key_slice_initializes_runs_and_reset_requires_new_key() {
    let mut decoder = Decoder {
        global: true,
        setup: Some(mono()),
        ..Decoder::default()
    };
    let mut media = Media {
        w: 8,
        h: 1,
        ..Media::default()
    };
    assert!(decoder.picture(&mut media, &[0, 255]).is_none());
    decoder.picture(&mut media, &[255, 255]).unwrap();
    decoder.picture(&mut media, &[0, 255]).unwrap();
    assert_eq!(decoder.planes, [vec![0; 8]]);
    decoder.reset();
    assert!(decoder.picture(&mut media, &[0, 255]).is_none());
}

#[test]
fn rgb_planes_share_runs_but_keep_separate_predictors() {
    let setup = Setup {
        rgb: true,
        chroma: true,
        ..mono()
    };
    let mut slice = Slice::default();
    slice
        .decode(&setup, true, [1, 1], Range::new(&[255, 255]))
        .unwrap();
    assert_eq!(pack(&slice.out, 8), [128; 3]);
    assert!(
        slice
            .decode(&setup, true, [1, 1], Range::new(&[255]))
            .is_none()
    );
}

#[test]
fn checked_picture_rejects_bad_checksum_and_impossible_slice_length() {
    let setup = Setup {
        version: 3,
        checked: true,
        ..mono()
    };
    let mut decoder = Decoder {
        global: true,
        setup: Some(setup),
        ..Decoder::default()
    };
    let mut media = Media {
        w: 8,
        h: 1,
        recovery: true,
        ..Media::default()
    };
    let mut frame = [255, 255, 0, 0, 2, 0, 0, 0, 0, 0];
    assert!(decoder.picture(&mut media, &frame).is_none());
    assert!(!decoder.slices[0].ready);
    frame[4] = 3;
    assert!(decoder.picture(&mut media, &frame).is_none());
}
