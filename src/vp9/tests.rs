//! VP9 frame boundary and uncompressed header regressions.
use super::*;

const REALTIME: &str = include_str!("../../tests/fixtures/vp9-realtime.ivf.b64");
const HIGH_DEPTH: &str = include_str!("../../tests/fixtures/vp9-440.ivf.b64");

fn first_frame(source: &str) -> Vec<u8> {
    let file = crate::codec_tests::fixture(source);
    let size = u32::from_le_bytes(file[32..36].try_into().unwrap()) as usize;
    file[44..44 + size].to_vec()
}

#[test]
fn key_frames_set_depth_subsampling_and_partial_edge_blocks() {
    for (source, width, profile, depth, sx) in [(REALTIME, 98, 0, 8, 1), (HIGH_DEPTH, 66, 3, 10, 0)]
    {
        let frame = first_frame(source);
        let h = Header::parse(&frame, &mut Decoder::default()).unwrap();
        assert!(h.key && h.show && h.independent && h.modes.intra);
        assert_eq!((h.width, h.height, h.profile), (width, 66, profile));
        assert_eq!((h.cols, h.rows), (width.div_ceil(8), 9));
        assert_eq!((h.format.depth, h.format.sx, h.format.sy), (depth, sx, 1));
        assert_eq!(h.refresh, 255);
        assert!(!h.compressed.is_empty() && h.compressed.end < frame.len());
    }
}

#[test]
fn incomplete_headers_cannot_borrow_bits_from_the_next_frame() {
    for source in [REALTIME, HIGH_DEPTH] {
        let frame = first_frame(source);
        let h = Header::parse(&frame, &mut Decoder::default()).unwrap();
        for end in 0..h.compressed.start {
            assert!(Header::parse(&frame[..end], &mut Decoder::default()).is_none());
        }
        let mut decoder = Decoder::default();
        let mut media = Media::default();
        assert!(
            decoder
                .packet(&mut media, &frame[..h.compressed.end - 1])
                .is_none()
        );
        assert!(media.frames.is_empty());
        decoder.packet(&mut media, &frame).unwrap();
        assert_eq!(media.frames.len(), 1);
    }
}

#[test]
fn reserved_profile_bit_and_sync_marker_are_checked() {
    let mut high = first_frame(HIGH_DEPTH);
    high[0] |= 8;
    assert!(Header::parse(&high, &mut Decoder::default()).is_none());
    let mut normal = first_frame(REALTIME);
    normal[1] ^= 1;
    assert!(Header::parse(&normal, &mut Decoder::default()).is_none());
}

#[test]
fn tile_lengths_exclude_the_prefix_and_last_tile_uses_the_remainder() {
    let mut data = &[0, 0, 0, 2, 3, 4, 5, 6, 7][..];
    assert_eq!(cut_tile(&mut data, true), Some(&[3, 4][..]));
    assert_eq!(cut_tile(&mut data, false), Some(&[5, 6, 7][..]));
    assert!(data.is_empty());
    let mut short = &[0, 0, 0, 4, 1, 2, 3][..];
    assert!(cut_tile(&mut short, true).is_none());
    assert_eq!(short, &[1, 2, 3]);
    assert!(cut_tile(&mut short, true).is_none());
}
