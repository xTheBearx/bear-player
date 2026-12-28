// Small deterministic corpus for decoder regression tests. Keep headers
// intact when mutating payloads to bound image dimensions and runtime.
use bear_player::{Media, bitmap, png};
#[test]
fn truncation_and_mutated_payloads() {
    let mut rgb = vec![];
    png::encode(&mut rgb, 12, 17, &vec![125; 12 * 17 * 3]).unwrap();
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0;";
    let mut y4m = b"YUV4MPEG2 W16 H16 F30:1 C420\nFRAME\n".to_vec();
    y4m.extend([128; 384]);
    let mut seed = 9273u32;
    for (source, head) in [(&rgb[..], 33), (&gif[..], 29), (&y4m[..], 29)] {
        assert!(Media::decode(source).is_some());
        for n in 0..source.len() {
            let _ = Media::decode(&source[..n]);
        }
        for _ in 0..1024 {
            let mut v = source.to_vec();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let i = head + seed as usize % (v.len() - head);
                v[i] ^= 1 << (seed >> 29);
            }
            if let Some(m) = Media::decode(&v) {
                assert!(m.duration().is_finite() && m.duration() > 0.);
                assert!(m.frames.iter().all(|p| p.len() == 3 * m.w * m.h));
            }
            let _ = bitmap::pgs(&v);
        }
    }
}

#[test]
fn program_without_video_payload() {
    // MPEG-1 pack followed by a video PES containing only its control byte.
    let data = [
        0, 0, 1, 0xba, 0x21, 0, 1, 0, 1, 0x80, 0, 1, 0, 0, 1, 0xe0, 0, 1, 0x0f,
    ];
    for n in 0..=data.len() {
        assert!(Media::decode(&data[..n]).is_none())
    }
}
