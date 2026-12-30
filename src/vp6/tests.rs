//! VP6 playback, framing and damaged packet checks.

use super::*;

/// Key pictures and others of random data, which mostly decode.
#[test]
fn random_data_gives_pictures() {
    let mut seed = 3u32;
    let mut byte = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as u8
    };
    for version in [6, 7, 8] {
        for apart in [0, 1] {
            let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
            let mut m = Media::default();
            // Nothing can start with a picture that refers to another.
            assert!(d.packet(&mut m, &[128, 1, 2, 3, 4]).is_none());
            for i in 0..40u8 {
                let key = i % 8 == 0;
                let mut data = vec![apart | (i % 64) << 1 | if key { 0 } else { 128 }];
                if key {
                    data.push(version << 3 | 2)
                }
                if apart == 1 {
                    data.extend([0, 60])
                }
                if key {
                    data.extend([2, 3, 2, 3])
                }
                data.extend((0..400).map(|_| byte()));
                d.packet(&mut m, &data).unwrap();
                assert_eq!(m.frames.len(), i as usize + 1);
            }
            assert_eq!((m.w, m.h), (40, 30));
            d.reset();
            assert!(d.packet(&mut m, &[128; 90]).is_none());
        }
    }
}
#[test]
fn size_changes_between_key_pictures() {
    let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
    let mut m = Media::default();
    for (rows, cols) in [(2, 3), (5, 7), (5, 7), (1, 1), (9, 2), (9, 2)] {
        let mut data = vec![20, 8 << 3 | 2, rows, cols, rows, cols];
        data.extend((0..400).map(|i| (i * 37 % 251) as u8));
        let _ = d.packet(&mut m, &data);
        data[0] |= 128;
        let _ = d.packet(&mut m, &data);
    }
}
#[test]
fn codes_follow_the_models() {
    // Even odds split the eleven tokens as their tree does.
    let code = Code::new(&[128; 11], &SPLIT);
    let mut lengths = [0; 12];
    for v in 0..1u32 << 12 {
        let bits = (v << 20).to_be_bytes();
        let mut b = Bits::new(&bits);
        let token = code.read(&mut b).unwrap();
        lengths[token] = b.pos
    }
    let total: f64 = lengths.iter().map(|&n| 0.5f64.powi(n as i32)).sum();
    assert_eq!(total, 1.);
}
