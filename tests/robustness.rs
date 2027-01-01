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

fn pcm_header(channels: u16, bits: u16, rate: u32, count: u32) -> Vec<u8> {
    let align = channels * (bits / 8);
    let size = count * align as u32;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    bytes.extend(channels.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * align as u32).to_le_bytes());
    bytes.extend(align.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    bytes
}

fn pcm_samples(
    draw: &mut impl FnMut() -> u32,
    bytes: &mut Vec<u8>,
    (channels, bits): (u16, u16),
    count: u32,
) -> Vec<[f32; 2]> {
    let mut expected = vec![];
    for _ in 0..count {
        let mut pair = [0.; 2];
        for sample in &mut pair[..channels as usize] {
            let value = draw() as i32;
            let signed = value >> (32 - bits);
            let code = if bits == 8 { signed + 128 } else { signed };
            bytes.extend(&code.to_le_bytes()[..bits as usize / 8]);
            *sample = signed as f32 / (1u32 << (bits - 1)) as f32;
        }
        if channels == 1 {
            pair[1] = pair[0]
        }
        expected.push(pair)
    }
    expected
}

#[test]
fn generated_pcm_packets() {
    // Fixed seed so a failing generated case has a stable ordinal in CI.
    let mut state = 123456789u32;
    let mut draw = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state
    };
    for case in 0..1024 {
        let channels = 1 + (draw() >> 31) as u16;
        let bits = [8u16, 16, 24, 32][(draw() >> 30) as usize];
        let rate = [8000u32, 44100, 48000, 96000][(draw() >> 30) as usize];
        let count = 2 * ((draw() % 100) + 1);
        let mut bytes = pcm_header(channels, bits, rate, count);
        let expected = pcm_samples(&mut draw, &mut bytes, (channels, bits), count);
        let m = Media::decode(&bytes).unwrap();
        assert_eq!(m.rate, rate);
        assert_eq!(m.samples, expected, "generated PCM case {case}");
        bytes[22..24].fill(0);
        assert!(Media::decode(&bytes).is_none());
    }
}

#[test]
fn damaged_png_does_not_prevent_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.png");
    let pixels = [125; 12 * 17 * 3];
    let mut png = vec![];
    png::encode(&mut png, 12, 17, &pixels).unwrap();

    // Incomplete IHDR, then a complete file with a bad IEND checksum.
    std::fs::write(&path, &png[..24]).unwrap();
    assert!(Media::open(&path).is_err());
    *png.last_mut().unwrap() ^= 1;
    std::fs::write(&path, &png).unwrap();
    assert!(Media::open(&path).is_err());
    *png.last_mut().unwrap() ^= 1;
    std::fs::write(&path, &png).unwrap();
    let image = Media::open(&path).unwrap();
    assert_eq!(image.frames.len(), 1);
    assert_eq!(image.frames[0], pixels);
}

#[test]
fn incomplete_y4m_keeps_only_complete_frames() {
    let mut movie = b"YUV4MPEG2 W16 H16 F30:1 C420\nFRAME\n".to_vec();
    movie.extend([128; 384]);
    assert!(Media::decode(&movie[..movie.len() - 1]).is_none());
    let first = Media::decode(&movie).unwrap();
    movie.extend(b"FRAME\n");
    movie.extend([64; 383]);
    let partial = Media::decode(&movie).unwrap();
    assert_eq!(partial.frames, first.frames);
    assert_eq!(partial.duration(), first.duration());
    movie.push(64);
    assert_eq!(Media::decode(&movie).unwrap().frames.len(), 2);
}

#[test]
fn pcm_requires_a_sample_rate_and_complete_samples() {
    // Two mono 16-bit samples at 8 kHz, +0.5 and -0.5.
    let mut wav = *b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\
        \x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\0\x40\0\xc0";
    assert_eq!(Media::decode(&wav).unwrap().samples, [[0.5; 2], [-0.5; 2]]);
    assert_eq!(
        Media::decode(&wav[..wav.len() - 1]).unwrap().samples,
        [[0.5; 2]]
    );
    assert!(Media::decode(&wav[..wav.len() - 3]).is_none());
    wav[24..28].fill(0);
    assert!(Media::decode(&wav).is_none());
}
