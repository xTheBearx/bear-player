// Exercise media decoding, captions and playback state transitions.
use bear_player::{Media, text::*};
use std::path::Path;

fn wave(tag: u16, bits: u16, data: &[u8]) -> Vec<u8> {
    let mut v = b"RIFF".to_vec();
    v.extend((36 + data.len() as u32).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0");
    v.extend(tag.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(8000u32.to_le_bytes());
    v.extend((1000 * bits as u32).to_le_bytes());
    v.extend((bits / 8).to_le_bytes());
    v.extend(bits.to_le_bytes());
    v.extend(b"data");
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v
}
#[test]
fn pcm_sign_and_channels() {
    for (bits, bytes) in [
        (8, vec![0, 128]),
        (16, vec![0, 128, 0, 0]),
        (24, vec![0, 0, 128, 0, 0, 0]),
        (32, vec![0, 0, 0, 128, 0, 0, 0, 0]),
    ] {
        let m = Media::decode(&wave(1, bits, &bytes)).unwrap();
        assert_eq!(m.samples, [[-1.; 2], [0.; 2]]);
        assert_eq!(m.duration(), 2. / 8000.)
    }
}
#[test]
fn g711() {
    assert_eq!(
        Media::decode(&wave(7, 8, &[0, 128, 255])).unwrap().samples,
        [[-32124. / 32768.; 2], [32124. / 32768.; 2], [0.; 2]]
    );
    assert_eq!(
        Media::decode(&wave(6, 8, &[0xd5, 0x55])).unwrap().samples,
        [[8. / 32768.; 2], [-8. / 32768.; 2]]
    )
}
#[test]
fn float_nan() {
    assert_eq!(
        Media::decode(&wave(3, 32, &f32::NAN.to_le_bytes()))
            .unwrap()
            .samples,
        [[0.; 2]]
    )
}
#[test]
fn malformed() {
    let b = wave(1, 16, &[0; 8]);
    for i in 0..b.len() {
        // An interrupted recording plays up to its last whole sample.
        let samples = Media::decode(&b[..i]).map_or(0, |m| m.samples.len());
        assert_eq!(samples, i.saturating_sub(44) / 2)
    }
    for tag in [17, 85, 255] {
        assert!(Media::decode(&wave(tag, 16, &[0; 10])).is_none())
    }
    assert!(Media::decode(b"YUV4MPEG2 W1 H1 F0:0\nFRAME\n123").is_none());
}
#[test]
fn luminance() {
    let m = Media::decode(b"YUV4MPEG2 W2 H1 Cmono F2:1\nFRAME\n\x10\xeb").unwrap();
    assert_eq!(m.duration(), 0.5);
    assert_eq!(m.frames[0], [0, 0, 0, 255, 255, 255])
}
#[test]
fn text_formats() {
    let s = subtitles("1\r\n00:00:01,250 --> 00:00:02,500\r\nHello\r\nworld");
    assert_eq!(s, [(1.25, 2.5, "Hello\nworld".into())]);
    assert_eq!(
        s,
        subtitles("WEBVTT\n\n00:01.250 --> 00:02.500 align:start\nHello\nworld")
    );
    assert_eq!(
        s,
        subtitles("Dialogue: 0,0:00:01.25,0:00:02.50,Default,,0,0,0,,Hello\\Nworld")
    );
    assert!(subtitles("00:02.3 --> 00:01.4\nBad").is_empty())
}
#[test]
fn play_order() {
    let p = playlist(
        Path::new("dir/test.pls"),
        "[playlist]\nFile2=b.wav\nFile1=a.wav",
    );
    assert_eq!(
        p,
        playlist(
            Path::new("dir/test.m3u8"),
            "\u{feff}#EXTM3U\na.wav\n#comment\nb.wav\nhttps://example.com"
        )
    );
    assert_eq!(p, [Path::new("dir/a.wav"), Path::new("dir/b.wav")])
}
