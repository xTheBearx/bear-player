//! Check frame counts and absolute offsets for fixed-stride streams.
use super::*;
#[test]
fn y4_probe_counts_only_complete_pictures_and_bounds_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("odd-end.y4m");
    let mut bytes = b"YUV4MPEG2 W4 H2 F25:1 Ip A1:1 C420\n".to_vec();
    let base = bytes.len() as u64;
    bytes.extend(b"FRAME\n");
    bytes.extend([128; 12]);
    bytes.extend(b"FRAME\n");
    std::fs::write(&path, &bytes).unwrap();
    let stream = Stream::probe(&path).unwrap();
    assert_eq!((stream.base, stream.stride, stream.count), (base, 18, 1));
    drop(stream);
    std::fs::write(&path, b"YUV4MPEG2 W8193 H2 F25:1 Ip A1:1 C420\n").unwrap();
    assert!(Stream::probe(&path).is_none());
}

#[test]
fn pcm_probe_preserves_absolute_byte_offset_and_frame_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tiny.au");
    let mut bytes = b".snd".to_vec();
    for field in [28u32, 8, 3, 44100, 2] {
        bytes.extend(field.to_be_bytes());
    }
    bytes.extend([0; 12]);
    std::fs::write(&path, bytes).unwrap();
    let stream = Stream::probe(&path).unwrap();
    assert!(matches!(stream.layout, Layout::Pcm(_)));
    assert_eq!((stream.base, stream.count), (28, 2));
}
