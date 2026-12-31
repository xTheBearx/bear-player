//! Header, reservoir and exponent checks for WMA Standard.
use super::*;
#[test]
fn reject_incompatible_headers() {
    let mut fmt = [0u8; 28];
    fmt[..4].copy_from_slice(&[0x61, 1, 2, 0]);
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&743u16.to_le_bytes());
    for size in [16, 18] {
        let t = Track::new(&fmt[..size], 743 * 8, &mut Cursor::new([]), 0).unwrap();
        assert!(t.lsp && t.starts.is_empty() && t.size_bits == 0);
    }
    for size in [15, 17, 19] {
        assert!(Track::new(&fmt[..size], 743 * 8, &mut Cursor::new([]), 0).is_none());
    }
    fmt[16] = 2;
    assert!(Track::new(&fmt[..20], 743 * 8, &mut Cursor::new([]), 0).is_none());
    fmt[16] = 10;
    fmt[22] = 1;
    let t = Track::new(&fmt, 743 * 8, &mut Cursor::new([]), 0).unwrap();
    assert_eq!(t.count(), 7 * 2048);
    assert!(
        t.frame(&mut Bits::new(&[255]), &mut History::default(), true)
            .is_none()
    );
    assert!(Track::new(&fmt, 743 * 8 - 1, &mut Cursor::new([]), 0).is_none());
    for flags in [2, 3, 7, 255] {
        fmt[22] = flags;
        assert!(Track::new(&fmt, 743 * 8, &mut Cursor::new([]), 0).is_none());
    }
}

#[test]
fn reservoir_bounds() {
    let mut fmt = [0u8; 28];
    fmt[..4].copy_from_slice(&[0x61, 1, 2, 0]);
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&16u16.to_le_bytes());
    fmt[16] = 10;
    fmt[22] = 3;
    let mut data = [0u8; 32];
    data[0] = 2;
    data[16] = 1;
    let parse = |d: &[u8]| Track::new(&fmt, 32, &mut Cursor::new(d), 0);
    assert_eq!(parse(&data).unwrap().count(), 2048);
    // One frame start in the first packet is enough when a later
    // packet completes it. The final unfinished frame is discarded.
    data[0] = 1;
    assert!(parse(&data).is_none());
    data[16] = 2;
    assert_eq!(parse(&data).unwrap().count(), 2048);
    data[0] = 2;
    data[16] = 1;
    assert!(parse(&data[..18]).is_none());
    data[17] = 255;
    assert!(parse(&data).is_none());
    data[17] = 0;
    data[16] = 0;
    assert!(parse(&data).is_none());
}

#[test]
fn wma2_extended_vlc_marker() {
    let mut fmt = [0u8; 28];
    fmt[..4].copy_from_slice(&[0x61, 1, 1, 0]);
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&743u16.to_le_bytes());
    for (tag, extra, flags, width) in [
        (0x61, 6, 13, 3),
        (0x61, 7, 13, 3),
        (0x61, 8, 13, 0),
        (0x61, 10, 13, 0),
        (0x61, 10, 21, 3),
        (0x60, 10, 13, 3),
    ] {
        fmt[0] = tag;
        fmt[16] = extra;
        fmt[if tag == 0x60 { 20 } else { 22 }] = flags;
        let track = Track::new(
            &fmt[..18 + extra as usize],
            743 * 8,
            &mut Cursor::new([0u8; 743 * 8]),
            0,
        )
        .unwrap();
        assert_eq!(track.size_bits, width);
        assert!(!track.lsp);
    }
}

fn legacy_format() -> [u8; 22] {
    let mut fmt = [0u8; 22];
    fmt[..4].copy_from_slice(&[0x60, 1, 1, 0]);
    fmt[4..8].copy_from_slice(&16000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&16u16.to_le_bytes());
    fmt[16] = 4;
    fmt[20] = 12;
    fmt
}

fn legacy_packets(packets: &[&str]) -> (Track, Cursor<Vec<u8>>) {
    let fmt = legacy_format();
    let mut data = Vec::new();
    for (i, body) in packets.iter().enumerate() {
        let header = if i == 0 { "0101" } else { "" };
        let bits = format!("{header}{body}");
        data.extend(
            u128::from_str_radix(&format!("{bits:0<128}"), 2)
                .unwrap()
                .to_be_bytes(),
        );
    }
    let mut input = Cursor::new(data);
    let track = Track::new(&fmt, input.get_ref().len() as u64, &mut input, 0).unwrap();
    (track, input)
}

#[test]
fn legacy_noise_layout_requires_consistent_packets() {
    let probe = |packets: &[&str]| legacy_packets(packets).0.compact_noise;
    let silent = "010010";
    let block = |flags: &str| {
        format!(
            "0110101000{flags}1{}{}011110010",
            "0".repeat(37),
            "000".repeat(8)
        )
    };
    let compact = block("");
    let ordinary = block("0000");
    assert!(!probe(&[silent, silent]));
    assert!(!probe(&[silent, &compact]));
    assert!(!probe(&[&ordinary, &ordinary]));
    assert!(probe(&[&compact, silent, &compact]));
    assert!(!probe(&[&compact, &compact, "111"]));
    let mut delayed = vec![silent; 40];
    delayed.extend([compact.as_str(), compact.as_str()]);
    assert!(probe(&delayed));
    for lead in [255, 256, 513] {
        verify_delayed_probe(lead, silent, &compact);
    }
}
fn verify_delayed_probe(lead: usize, silent: &str, compact: &str) {
    let mut delayed = vec![silent; lead];
    delayed.extend([compact, compact, silent]);
    let (mut track, mut input) = legacy_packets(&delayed);
    assert!(!track.compact_noise);
    assert_eq!(input.position(), 256 * 16);
    let mut media = Media::default();
    track
        .load(&mut input, 0, &mut media, (lead - 1) * 512)
        .unwrap();
    assert!(track.compact_noise);
    assert_eq!(track.probe_at, None);
    let decoded = media.samples.clone();
    track.load(&mut input, 0, &mut media, 0).unwrap();
    assert!(media.samples.iter().flatten().all(|&x| x == 0.));
    track
        .load(&mut input, 0, &mut media, (lead - 1) * 512)
        .unwrap();
    assert_eq!(media.samples, decoded);
}

#[test]
fn silent_probes_bound_input_at_nonzero_offsets() {
    let mut fmt = legacy_format();
    // A long silent stream must not cause an unbounded read. Supply
    // only the prefix at a nonzero stream offset, with no trailing data.
    for (stride, count) in [(16u16, 256usize), (32768, 32)] {
        fmt[12..14].copy_from_slice(&stride.to_le_bytes());
        let end = 17 + usize::from(stride) * count;
        let mut input = Cursor::new(vec![0u8; end]);
        let bytes = u64::from(stride) * 1000;
        let track = Track::new(&fmt, bytes, &mut input, 17).unwrap();
        assert!(!track.compact_noise);
        assert_eq!(input.position(), end as u64);
    }
}

#[test]
fn alternate_exponent_edges() {
    let full = alternate_grid(44100, 2048, 0, 4);
    assert_eq!(full[..8], [1, 5, 6, 10, 11, 12, 16, 17]);
    assert_eq!(full[125..], [544, 2048]);
    for (shift, bands) in [127, 102, 77, 52, 27].into_iter().enumerate() {
        let edges = alternate_grid(44100, 2048, shift, 4);
        assert_eq!(edges.len(), bands);
        assert_eq!(edges.last(), Some(&(2048 >> shift)));
        assert!(edges.windows(2).all(|pair| pair[0] < pair[1]));
    }
    assert_eq!(alternate_grid(8000, 512, 0, 2).len(), 114);
    assert_eq!(
        alternate_grid(16000, 512, 2, 2),
        (4..=128).step_by(4).collect::<Vec<_>>()
    );
}
