//! Packet resynchronization, metadata and tag boundaries.

use super::*;

#[test]
fn packet_anchors_follow_metadata_and_resynchronized_frames() {
    let mut bytes = b"ID3\x04\0\0\0\0\0\0".to_vec();
    let mut frame = vec![255, 0xfb, 0x90, 0xc0];
    let stride = mp3::header(&frame).unwrap().1;
    frame.resize(stride, 0);
    bytes.extend(frame.repeat(256));
    bytes.extend([1, 2]);
    bytes.extend(frame.repeat(2));
    let mut input = BufReader::new(std::io::Cursor::new(&bytes));
    let index = Compressed::index(&mut input, 0, bytes.len() as u64, None).unwrap();
    assert_eq!(index.anchors, [10, 12 + 256 * stride as u64]);
    assert_eq!(index.specs(), (44100, 258 * 1152));
}

#[test]
fn ape_tag_requires_flag_byte_and_forward_progress() {
    let mut h = [0; 32];
    h[..8].copy_from_slice(b"APETAGEX");
    for n in 0..=32 {
        assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, n), None);
    }
    h[23] = 32;
    assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, 32), Some(32));
    h[12] = 16;
    assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, 32), Some(48));
}
