// Check sample and frame accuracy across stream seeks.
use bear_player::Media;
use std::{
    fs::{File, remove_file},
    io::{Seek, SeekFrom, Write},
};
#[test]
fn sparse_audio() {
    let path = std::env::temp_dir().join(format!("bear-{}.wav", std::process::id()));
    let mut f = File::create(&path).unwrap();
    let len = 1u32 << if cfg!(windows) { 22 } else { 30 };
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(len + 36).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data")
        .unwrap();
    f.write_all(&len.to_le_bytes()).unwrap();
    f.seek(SeekFrom::Start(44 + len as u64 - 2)).unwrap();
    f.write_all(&16384i16.to_le_bytes()).unwrap();
    drop(f);
    let mut m = Media::playback(&path).unwrap();
    assert_eq!(m.duration(), len as f64 / 16000.);
    assert_eq!(m.sample(len as usize / 2 - 1).unwrap(), [0.5; 2]);
    assert_eq!(m.sample(0).unwrap(), [0.; 2]);
    assert!(m.samples.len() <= 32768);
    drop(m);
    remove_file(path).unwrap()
}

#[test]
fn truncated_packets_are_rejected() {
    for input in [
        &[0xff, 0xfb, 0x90, 0, 0, 0, 0][..],
        &[0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc],
        &[0, 0, 0, 1, 0x67, 66, 0, 30, 0xff],
        &[0, 0, 1, 0x65, 0xff],
        b"ID3\x04\x00\x00\x7f\x7f\x7f\x7f",
    ] {
        assert!(Media::decode(input).is_none())
    }
}

#[test]
fn y4m_crosses_old_limit() {
    let path = std::env::temp_dir().join(format!("bear-{}.y4m", std::process::id()));
    let mut file = File::create(&path).unwrap();
    let header = b"YUV4MPEG2 W2 H1 F25:1 Cmono\n";
    let frames = if cfg!(windows) { 1024 } else { 80_000_000 };
    file.write_all(header).unwrap();
    file.write_all(b"FRAME\n\x10\x10").unwrap();
    file.seek(SeekFrom::Start(header.len() as u64 + 8 * (frames - 1)))
        .unwrap();
    file.write_all(b"FRAME\n\xeb\xeb").unwrap();
    drop(file);
    let mut m = Media::playback(&path).unwrap();
    assert!(m.is_streaming());
    assert_eq!(m.duration(), frames as f64 / 25.);
    m.prepare(frames as usize - 1).unwrap();
    assert_eq!(m.frames, [vec![255; 6]]);
    m.prepare(0).unwrap();
    assert_eq!(m.frames, [vec![0; 6]]);
    drop(m);
    remove_file(path).unwrap()
}
