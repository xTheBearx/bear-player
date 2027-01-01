// Verify random access in large containers using two VP8 keyframes.
use bear_player::Media;
use std::io::{Seek, SeekFrom, Write};

// Two 32x32 VP8 keyframes generated from solid colors with libvpx.
const RED: &[u8] = &[
    16, 3, 0, 157, 1, 42, 32, 0, 32, 0, 0, 71, 8, 133, 133, 136, 153, 132, 136, 2, 2, 2, 117, 170,
    3, 248, 3, 250, 2, 8, 89, 46, 144, 112, 254, 253, 110, 243, 255, 228, 111, 227, 231, 70, 255,
    200, 227, 255, 252, 74, 158, 227, 137, 227, 255, 252, 70, 128,
];
const BLUE: &[u8] = &[
    208, 2, 0, 157, 1, 42, 32, 0, 32, 0, 0, 71, 8, 133, 133, 136, 153, 132, 136, 2, 2, 2, 117, 170,
    3, 248, 2, 8, 33, 41, 158, 112, 254, 255, 77, 18, 255, 252, 74, 167, 241, 42, 159, 196, 170,
    127, 241, 42, 159, 253, 24, 127, 12, 63, 134, 31, 222, 16,
];
fn elem(id: &[u8], data: &[u8]) -> Vec<u8> {
    let size = (1 << 28 | data.len() as u32).to_be_bytes();
    [id, &size, data].concat()
}
fn cluster(time: u8, frame: &[u8]) -> Vec<u8> {
    let mut data = elem(&[0xe7], &[time]);
    data.extend(elem(&[0xa3], &[&[0x81, 0, 0, 0x80][..], frame].concat()));
    elem(&[0x1f, 0x43, 0xb6, 0x75], &data)
}

fn write_tracks(file: &mut std::fs::File, ext: &str) {
    let mut video = vec![0xd7, 0x81, 1, 0x83, 0x81, 1];
    video.extend(elem(&[0x86], b"V_VP8"));
    video.extend(elem(&[0xe0], &[0xb0, 0x81, 32, 0xba, 0x81, 32]));
    let mut tracks = elem(&[0xae], &video);
    let mut audio = vec![0xd7, 0x81, 2, 0x83, 0x81, 2];
    if ext == "mkv" {
        audio.extend(elem(&[0x86], b"A_PCM/INT/LIT"));
        audio.extend(elem(&[0xe1], &[0x62, 0x64, 0x81, 16]));
    } else {
        audio.extend(elem(&[0x86], b"A_OPUS"));
        audio.extend(elem(
            &[0x63, 0xa2],
            b"OpusHead\x01\x01\0\0\x80\xbb\0\0\0\0\0",
        ));
    }
    tracks.extend(elem(&[0xae], &audio));
    file.write_all(&elem(&[0x16, 0x54, 0xae, 0x6b], &tracks))
        .unwrap();
}

fn write_void(file: &mut std::fs::File, ext: &str, space: u64) {
    let mut first = cluster(0, RED);
    first.splice(4..8, [0xff]);
    file.write_all(&first).unwrap();
    file.write_all(&[0xec]).unwrap();
    file.write_all(&(space | (1 << 56)).to_be_bytes()).unwrap();
    file.seek(SeekFrom::Current(space as i64)).unwrap();
    let mut sound = elem(&[0xe7], &[0]);
    let block = if ext == "mkv" {
        let mut block = vec![0x82, 0, 0, 0x84, 1];
        block.resize(32005, 0);
        block.extend([0, 64, 0, 0]);
        block
    } else {
        vec![0x82, 0, 0, 0x82, 1, 3, 0xf8, 255, 254, 0xf8, 255, 254]
    };
    sound.extend(elem(&[0xa3], &block));
    file.write_all(&elem(&[0x1f, 0x43, 0xb6, 0x75], &sound))
        .unwrap();
    file.write_all(&cluster(40, BLUE)).unwrap();
}

fn check_frames(path: &std::path::Path, ext: &str) {
    let mut readers = vec![Media::playback_track(path, 0).unwrap()];
    if cfg!(unix) {
        readers.push(Media::open(path).unwrap());
    }
    for mut m in readers {
        assert!(m.is_streaming());
        let red = m.frames[0].clone();
        m.prepare(1).unwrap();
        assert_eq!(m.frames.len(), 1);
        assert_ne!(red, m.frames[0]);
        m.prepare(0).unwrap();
        assert_eq!(red, m.frames[0]);
        if ext == "mkv" {
            assert_eq!(m.sample(16000).unwrap(), [0.5; 2]);
            assert_eq!(m.sample(0).unwrap(), [0.; 2]);
        } else {
            assert_eq!(m.samples.len(), 1920);
        }
    }
}

#[test]
fn matroska_seek_across_large_void() {
    let dir = tempfile::tempdir().unwrap();
    for (ext, space) in [("mkv", 513u64 << 20), ("webm", (1u64 << 32) + 100)] {
        // Seeking past EOF need not create a sparse extent on Windows.
        let space = if cfg!(unix) { space } else { 65536 };
        let path = dir.path().join(format!("movie.{ext}"));
        let mut file = std::fs::File::create(&path).unwrap();
        let doc = if ext == "mkv" { "matroska" } else { "webm" };
        file.write_all(&elem(
            &[0x1a, 0x45, 0xdf, 0xa3],
            &elem(&[0x42, 0x82], doc.as_bytes()),
        ))
        .unwrap();
        // An unknown size Segment, as produced by a non-seekable muxer.
        file.write_all(&[0x18, 0x53, 0x80, 0x67, 1, 255, 255, 255, 255, 255, 255, 255])
            .unwrap();
        write_tracks(&mut file, ext);
        write_void(&mut file, ext, space);
        drop(file);
        check_frames(&path, ext);
    }
}
