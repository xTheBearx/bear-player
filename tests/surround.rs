//! Films with more than two channels keep them all, next to the stereo mix.
use bear_player::Media;

fn wave(channels: u16, mask: u32, frames: usize) -> Vec<u8> {
    let stride = channels * 2;
    let mut b = b"RIFF\0\0\0\0WAVEfmt \x28\0\0\0\xfe\xff".to_vec();
    b.extend(channels.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend((48000 * stride as u32).to_le_bytes());
    b.extend(stride.to_le_bytes());
    b.extend(b"\x10\0\x16\0\x10\0");
    b.extend(mask.to_le_bytes());
    b.extend(b"\x01\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71data");
    b.extend((frames as u32 * stride as u32).to_le_bytes());
    for i in 0..frames {
        for c in 0..channels as usize {
            // Each channel has a level of its own, and time shows too.
            b.extend(((c as i16 + 1) * 2048 + (i % 1000) as i16).to_le_bytes())
        }
    }
    let size = (b.len() - 8) as u32;
    b[4..8].copy_from_slice(&size.to_le_bytes());
    b
}

fn check_channels(m: &mut Media, mask: usize, places: [usize; 8]) {
    for i in [0, 1, 39999, 5, 32768, 32767] {
        m.sample(i).unwrap();
        let all = m.full(i).unwrap();
        for (v, c) in all.iter().zip(places) {
            let level = ((c + 1) * 2048 + i % 1000) as f32 / 32768.;
            let want = if c == 9 { 0. } else { level };
            assert!((v - want).abs() < 1e-6, "{mask:x} {i} {c}: {all:?}")
        }
    }
}

#[test]
fn every_channel_arrives() {
    let dir = tempfile::tempdir().unwrap();
    // Which channel each speaker plays: front, centre, low, back and side.
    for (mask, places) in [
        (0x3fusize, [0, 1, 2, 3, 9, 9, 4, 5]),
        (0x60f, [0, 1, 2, 3, 9, 9, 4, 5]),
        (0x63f, [0, 1, 2, 3, 4, 5, 6, 7]),
        (0x33, [0, 1, 9, 9, 9, 9, 2, 3]),
        (0x7, [0, 1, 2, 9, 9, 9, 9, 9]),
    ] {
        let channels = mask.count_ones() as u16;
        let path = dir.path().join("sound.wav");
        std::fs::write(&path, wave(channels, mask as u32, 40000)).unwrap();
        let mut m = Media::playback(&path).unwrap();
        check_channels(&mut m, mask, places);
    }
    // Stereo sound has no channels beside it.
    for mask in [3, 4] {
        let path = dir.path().join("stereo.wav");
        std::fs::write(&path, wave(if mask == 3 { 2 } else { 1 }, mask, 100)).unwrap();
        let mut m = Media::playback(&path).unwrap();
        assert!(m.sample(7).unwrap()[1] > 0.);
        assert!(m.full(7).is_none())
    }
}
