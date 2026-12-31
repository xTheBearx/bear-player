//! Packet splits, pitch windows and seek regressions for WMA Voice.
use super::pulse::offset;
use super::*;
fn bytes(s: &str) -> Vec<u8> {
    s.as_bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| b.iter().fold(0u8, |acc, &x| 2 * acc + (x - b'0')))
        .collect()
}
fn format(stride: u16) -> Vec<u8> {
    let mut f = vec![0; 64];
    f[0] = 10;
    f[2] = 1;
    f[4..8].copy_from_slice(&8000u32.to_le_bytes());
    f[12..14].copy_from_slice(&stride.to_le_bytes());
    f[14] = 16;
    f[16] = 46;
    let table = (0..17)
        .map(|i| format!("{:03b}", i / 3))
        .collect::<String>();
    f[40..47].copy_from_slice(&bytes(&format!("{table}00000")));
    f
}
fn packet(seq: u8, starts: u8, carry: u8, s: &str) -> Vec<u8> {
    bytes(&format!("{seq:04b}0{starts:06b}{carry:07b}{s:0<110}"))
}
#[test]
fn noise_phase_advances_through_speech_and_wraps() {
    let g = format!("10{}", "0".repeat(102));
    let data = packet(0, 1, 0, &g);
    let mut fmt = format(16);
    fmt[36..40].copy_from_slice(&0x031980a7u32.to_le_bytes());
    let track = Track::new(&fmt, 16, &mut Cursor::new(&data), 0).unwrap();
    let mut state = track.checkpoints[0].clone();
    state.frame_counter = 65533;
    let mut group = track.groups.into_iter().next().unwrap();
    group.frames = [SPEECH, SPEECH, 100];
    state.render(&group, false, None).unwrap();
    assert_eq!(state.frame_counter, 1);
    assert_eq!(state.excitation[HISTORY - 160], COMFORT[0] * GAIN[100]);
    fmt[36] = 0x31; // reserved denoise strength 12
    assert!(Track::new(&fmt, 16, &mut Cursor::new(data), 0).is_none());
}

#[test]
fn split_trim_and_continuation() {
    let g = format!(
        "11{:012b}{}",
        345,
        format!("{:024b}00{:08b}", 234, 100).repeat(3)
    );
    let h = format!("10{}", "0".repeat(102));
    let a = packet(0, 1, 0, &g[..110]);
    let b = packet(1, 1, 6, &format!("{}{h}", &g[110..]));
    let mut m = Media::default();
    assert!(decode(&mut m, &format(16), &a).is_none());
    assert!(decode(&mut m, &format(16), &b).is_none());
    decode(&mut m, &format(16), &[a, b].concat()).unwrap();
    assert_eq!(m.samples.len(), 825);
    let mut other = Media::default();
    let joined = bytes(&format!("0000000001000000000{g}0{h}"));
    decode(&mut other, &format(30), &joined).unwrap();
    assert_eq!(m.samples, other.samples);
}
#[test]
fn wide_group_spans_three_packets() {
    let mut g = format!("11{:012b}", 417);
    for (index, gain) in [(0x355555555u64, 64), (0x123456789, 87), (0x3b4567890, 134)] {
        g.push_str(&format!("{index:034b}00{gain:08b}"));
    }
    // 10-byte packets have 62 usable bits after the header.
    let mut packets = Vec::new();
    for (i, part) in [&g[..62], &g[62..124], &g[124..]].iter().enumerate() {
        let starts = usize::from(i == 0);
        let carry = if i == 0 { 0 } else { part.len() };
        packets.extend(bytes(&format!(
            "{i:04b}0{starts:06b}{carry:07b}{part:0<62}"
        )));
    }
    let mut fmt = format(10);
    fmt[37] = 0x50;
    let mut split = Media::default();
    assert!(decode(&mut split, &fmt, &packets[..20]).is_none());
    decode(&mut split, &fmt, &packets).unwrap();
    fmt[12] = 21;
    let mut full = Media::default();
    let joined = bytes(&format!("0000000000100000000{g}000"));
    decode(&mut full, &fmt, &joined).unwrap();
    assert_eq!(full.samples.len(), 417);
    assert_eq!(split.samples, full.samples);
}
#[test]
fn longest_noise_code_split_inside_gain() {
    let mut fmt = format(24);
    fmt[37] = 16;
    // Assign the terminal fourteen-bit code to comfort noise.
    let table = (0..17)
        .map(|i| {
            format!(
                "{:03b}",
                match i {
                    0 => 7,
                    _ => i / 3,
                }
            )
        })
        .collect::<String>();
    fmt[40..47].copy_from_slice(&bytes(&format!("{table}00000")));
    let g = format!(
        "11{:012b}{}",
        480,
        format!("{:034b}11111111111111{:08b}", 1, 87).repeat(3)
    );
    assert_eq!(g.len(), 182);
    let mut m = Media::default();
    // 19 bits for the packet header and 173 available payload bits.
    let mut data = bytes(&format!("0000000000100000000{}", &g[..173]));
    data.extend(bytes(&format!("0001000000000001001{:0<173}", &g[173..])));
    decode(&mut m, &fmt, &data).unwrap();
    assert_eq!(m.samples.len(), 480);
    data[8] ^= 16; // Corrupt the first escape pair.
    assert!(decode(&mut m, &fmt, &data).is_none());
}
#[test]
fn postfilter_seek_restores_noise_and_speech_history() {
    let mut fmt = format(23);
    fmt[36..40].copy_from_slice(&0x4edu32.to_le_bytes());
    let mut data = Vec::new();
    for i in 0..132 {
        let noise = format!("{:024b}00{:08b}", 0x123456, 92);
        let speech = format!(
            "{:024b}01{:08b}{:06b}{:08b}{:06b}",
            0x555555,
            i,
            31,
            255 - i,
            35
        );
        let g = format!("10{speech}{noise}{speech}");
        data.extend(bytes(&format!("{:04b}000000100000000{g:0<165}", i % 16)));
    }
    let mut full = Media::default();
    decode(&mut full, &fmt, &data).unwrap();
    let mut track = Track::new(&fmt, data.len() as u64, &mut Cursor::new(&data), 0).unwrap();
    let mut m = Media::default();
    for pos in [129, 64, 0, 16, 63, 128, 65] {
        track.load(&mut m, pos * 480).unwrap();
        assert_eq!(m.origin, pos * 480);
        assert_eq!(
            m.samples,
            full.samples[m.origin..m.origin + m.samples.len()]
        );
    }
    fmt[36] &= !1;
    decode(&mut m, &fmt, &data).unwrap();
    assert_ne!(m.samples, full.samples);
}

#[test]
fn fixed_speech_split_and_gain_extremes() {
    let mut g = String::from("10");
    for gain in [0, 1, 63] {
        g.push_str(&format!(
            "{:024b}01{:08b}{gain:06b}{:08b}{gain:06b}",
            0x555555, 0, 255
        ));
    }
    let first = packet(0, 1, 0, &g[..110]);
    let last = packet(1, 0, 54, &g[110..]);
    let mut m = Media::default();
    assert!(decode(&mut m, &format(16), &first).is_none());
    decode(&mut m, &format(16), &[first, last].concat()).unwrap();
    assert_eq!(m.samples.len(), 480);
    assert!(m.samples[..320].iter().all(|x| *x == [0., 0.]));
    assert!(m.samples[320..].iter().any(|x| x[0].abs() > 0.01));
    let mut complete = Media::default();
    let data = bytes(&format!("0000000000100000000{g}0"));
    decode(&mut complete, &format(23), &data).unwrap();
    assert_eq!(m.samples, complete.samples);
}
#[test]
fn residual_header_survives_mode_change_across_split() {
    let speech = format!("01{:08b}{:06b}{:08b}{:06b}", 120, 37, 34, 16);
    let group = format!("10{:048b}{}", 0x222222aabbccu64, speech.repeat(3));
    let independent = format!("10{}", "0".repeat(102));
    let mut first = packet(0, 1, 0, &group[..110]);
    first[0] |= 8;
    let continuation = packet(1, 0, 30, &group[110..]);
    let next = packet(2, 1, 0, &independent);
    let mut split = Media::default();
    assert!(decode(&mut split, &format(16), &first).is_none());
    decode(
        &mut split,
        &format(16),
        &[first, continuation, next].concat(),
    )
    .unwrap();
    let mut full = Media::default();
    let a = bytes(&format!("0000100000100000000{group}0"));
    let b = bytes(&format!("0001000000100000000{independent:0<141}"));
    decode(&mut full, &format(20), &[a, b].concat()).unwrap();
    assert_eq!(full.samples.len(), 960);
    assert_eq!(full.samples, split.samples);
}
#[test]
fn adaptive_pulses_split_across_multiple_packets() {
    // Type 16 has eight blocks with ten pulses each. Use a fractional
    // starting lag and two pulses sharing each position.
    let mut frame = format!("{:024b}111111111101", 0x555555);
    for j in 0..8 {
        frame.push_str(if j == 0 { "01010001" } else { "10000" });
        frame.push_str(&"10000".repeat(5));
        frame.push_str("0101000");
    }
    let g = format!("10{}", frame.repeat(3));
    let mut packets = Vec::new();
    for (i, chunk) in g.as_bytes().chunks(110).enumerate() {
        let part = std::str::from_utf8(chunk).unwrap();
        packets.extend(packet(
            i as u8,
            u8::from(i == 0),
            if i == 0 { 0 } else { chunk.len() as u8 },
            part,
        ));
    }
    let mut split = Media::default();
    assert!(decode(&mut split, &format(16), &packets[..packets.len() - 16]).is_none());
    decode(&mut split, &format(16), &packets).unwrap();
    let mut full = Media::default();
    let contiguous = bytes(&format!("0000000000100000000000{g:0<1130}"));
    decode(&mut full, &format(144), &contiguous).unwrap();
    assert_eq!(full.samples.len(), 480);
    assert_eq!(split.samples, full.samples);
    assert!(split.samples.iter().any(|x| x[0].abs() > 0.001));
}
#[test]
fn asymmetric_pitch_limits_and_truncation() {
    // 11.025 kHz has 177 usable codes in an eight-bit pitch field.
    let mut fmt = format(64);
    fmt[4..8].copy_from_slice(&11025u32.to_le_bytes());
    let frame = |pitch: u8| format!("{:024b}1100{pitch:08b}{}", 0x555555, "0".repeat(80));
    let packet = |pitch: u8| {
        bytes(&format!(
            "0000000000100000000010{:0<490}",
            frame(pitch).repeat(3)
        ))
    };
    let mut m = Media::default();
    for pitch in [0, 176] {
        decode(&mut m, &fmt, &packet(pitch)).unwrap();
        assert_eq!(m.samples.len(), 480);
        assert!(m.samples.iter().all(|s| s[0].is_finite()));
    }
    for pitch in [177, 255] {
        assert!(decode(&mut m, &fmt, &packet(pitch)).is_none())
    }
    fmt[12] = 43;
    assert!(decode(&mut m, &fmt, &packet(0)[..43]).is_none());
}
#[test]
fn window_tracks_and_boundaries() {
    assert_eq!(
        [offset(0), offset(14), offset(15), offset(93)],
        [-11, 18, 17, 159]
    );
    // At pitch 100 and center 13, the second extra pulse is
    // determined by the first block's choice of position zero.
    let pair = windows((100 << 54) | (12 << 48), 0).unwrap();
    for (block, expected) in pair.iter().zip([[0, 1, 2, 3], [16, 21, 22, 23]]) {
        let active: Vec<_> = block
            .pulses
            .iter()
            .enumerate()
            .filter_map(|(i, v)| (*v != 0.).then_some(i))
            .collect();
        assert_eq!(active, expected);
    }
    // An extra pulse cannot be placed beyond the available positions.
    assert!(windows((20 << 54) | (12 << 48) | (31 << 31), 0).is_none());
    // Extended offset 93 puts the first block outside the window.
    let pair = windows((100 << 54) | (255 << 46), 0).unwrap();
    assert_eq!(&pair[0].pulses[..2], &[2., 1.]);
}
#[test]
fn reject_other_modes() {
    let mut m = Media::default();
    let data = packet(0, 1, 0, "10");
    let music = packet(0, 1, 0, "00");
    assert!(decode(&mut m, &format(16), &music).is_none());
    let invalid = packet(0, 1, 0, &format!("10{}111111111111", "0".repeat(24)));
    assert!(decode(&mut m, &format(16), &invalid).is_none());
    // Five escapes followed by 10 select slot 17, unassigned in
    // the default table. It must not be indexed as frame type 17.
    let hole = packet(0, 1, 0, &format!("10{}111111111110", "0".repeat(24)));
    assert!(decode(&mut m, &format(16), &hole).is_none());
    decode(&mut m, &format(16), &data).unwrap();
    let reference = m.samples.clone();
    for metadata in [8, 128] {
        let mut f = format(16);
        f[37] = metadata;
        decode(&mut m, &f, &data).unwrap();
        assert_eq!(m.samples, reference);
    }
    for (i, v) in [(36, 48), (40, 32), (40, 252)] {
        let mut f = format(16);
        f[i] = v;
        assert!(decode(&mut m, &f, &data).is_none());
    }
    decode(&mut m, &format(16), &data).unwrap();
}

// Regeneration uses floating-point fitting, but routine builds should
// always use the reviewed coefficient sets bit for bit, including signs.
#[test]
fn calibrated_tables_are_unchanged() {
    use sha2::{Digest, Sha256};
    let banks = [
        (
            include_str!("../generated/wmavoice_tables.rs"),
            "10cee8124a05d781fc191fcf8e3e2ec1e6c2f835eca611e4ed89c9ace1cfd396",
        ),
        (
            include_str!("../generated/wmavoice_adaptive.rs"),
            "86a1a4e6edb7108fd8674c0ddbd753f2739ce001ec7258b64d4e7838282fb0be",
        ),
        (
            include_str!("../generated/wmavoice_residual.rs"),
            "81ebf687f574a6f5d2aa7513bdeb3794c0a4c038f9a41dd978f9b8468327c457",
        ),
    ];
    for (source, expected) in banks {
        let bytes = source.replace("\r\n", "\n");
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected);
    }
}
