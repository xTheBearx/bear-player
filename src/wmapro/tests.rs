//! WMA Professional and Lossless packet, transform and boundary regressions.
use super::*;
#[test]
fn rate_cutoffs_and_frame_options() {
    for (rate, base) in [
        (8000, 512),
        (16000, 512),
        (16001, 1024),
        (22050, 1024),
        (22051, 2048),
        (48000, 2048),
        (48001, 4096),
        (96000, 4096),
        (96001, 8192),
        (192000, 8192),
    ] {
        assert_eq!(frame_samples(rate, 64), Some(base));
        assert_eq!(frame_samples(rate, 66), (base <= 4096).then_some(2 * base));
        assert_eq!(frame_samples(rate, 68), Some(base / 2));
        assert_eq!(frame_samples(rate, 70), Some(base / 4));
    }
    for rate in [0, 7999, 192001, usize::MAX] {
        assert_eq!(frame_samples(rate, 64), None);
    }
}

#[test]
fn split_variable_layout() {
    // Sixteen one-unit blocks, each explicit mask selects all eight channels.
    let word = format!("0{}11{:014b}1{:014b}1", "111111110000".repeat(15), 19, 8111);
    let mut data = [0; 28];
    for (i, x) in word.bytes().enumerate() {
        data[i / 8] |= (x - b'0') << (7 - i % 8);
    }
    for cut in 0..=word.len() {
        let mut prefix = Prefix::default();
        let mut bits = Bits::new(&data);
        prefix.append(bits.clone(), cut).unwrap();
        if cut < word.len() {
            assert!(crate::wmalossless::header(&mut prefix.bits(), 8192, 4, 8).is_none());
        }
        bits.skip(cut).unwrap();
        prefix.append(bits, word.len() - cut).unwrap();
        assert_eq!(
            crate::wmalossless::header(&mut prefix.bits(), 8192, 4, 8),
            Some((true, 81))
        );
    }
    // One unit then four units are requested in a four-unit frame.
    assert!(crate::wmalossless::header(&mut Bits::new(&[0b10011000]), 512, 2, 1).is_none());
}

#[test]
fn split_trim_headers() {
    for trim in [0, 13, 511, 512, 513] {
        let word = (0b111u32 << 29) | (27 << 19) | (1 << 18) | (trim << 8) | (1 << 7);
        let bytes = word.to_be_bytes();
        for cut in 0..=25 {
            let mut prefix = Prefix::default();
            let mut bits = Bits::new(&bytes);
            prefix.append(bits.clone(), cut).unwrap();
            if cut < 25 {
                assert!(crate::wmalossless::header(&mut prefix.bits(), 512, 0, 1).is_none());
            }
            bits.skip(cut).unwrap();
            prefix.append(bits, 25 - cut).unwrap();
            assert_eq!(
                crate::wmalossless::header(&mut prefix.bits(), 512, 0, 1),
                512usize.checked_sub(trim as usize).map(|n| (true, n))
            );
        }
    }
}

#[test]
fn split_pro_trim_headers() {
    for tail in [0, 1, 500, 501, 502, 512] {
        let word = (0b11u32 << 30) | (11 << 20) | (1 << 19) | (tail << 9);
        let bytes = word.to_be_bytes();
        for cut in 0..=23 {
            let mut prefix = Prefix::default();
            let mut bits = Bits::new(&bytes);
            prefix.append(bits.clone(), cut).unwrap();
            if cut < 23 {
                assert!(Track::trim(&mut prefix.bits(), 1, 512, false).is_none());
            }
            bits.skip(cut).unwrap();
            prefix.append(bits, 23 - cut).unwrap();
            assert_eq!(
                Track::trim(&mut prefix.bits(), 1, 512, false),
                (tail <= 501).then_some(11..512 - tail as usize)
            );
        }
    }
}

#[test]
fn stereo_rotations_are_orthogonal_and_bounded() {
    for angle in 0..64u8 {
        for signs in 0..4u8 {
            let data = [0xc0 | angle, signs << 6 | 0x20];
            let mut b = Bits::new(&data);
            let group = Coupling::read(&mut b, 2, 26, true).unwrap().remove(0);
            assert_eq!(b.pos, 11);
            let [a, c, ..] = group.matrix[0];
            let [d, e, ..] = group.matrix[1];
            assert!((a * a + c * c - 1.).abs() < 1e-12);
            assert!((d * d + e * e - 1.).abs() < 1e-12);
            assert!((a * d + c * e).abs() < 1e-12);
            for end in 0..11 {
                let mut b = Bits::new(&data);
                b.end = end;
                assert!(Coupling::read(&mut b, 2, 26, true).is_none());
            }
        }
    }
}

#[test]
fn sparse_escape_must_fit_the_envelope() {
    // Nine-bit escape, magnitude 3, skip 25 bands, positive sign.
    let bytes = [0x86, 0x01, 0xe6];
    let decode = |end, bands| {
        let mut b = Bits::new(&bytes);
        b.end = end;
        let mut env = Envelope {
            shift: 1,
            step: 4,
            values: [0; 28],
        };
        env.update(&mut b, bands)?;
        Some((b.pos, env.values[25]))
    };
    for end in 0..23 {
        assert_eq!(decode(end, 26), None);
    }
    assert_eq!(decode(23, 25), None);
    assert_eq!(decode(23, 26), Some((23, 12)));
    assert_eq!(decode(23, 27), None); // missing terminator
}

#[test]
fn escaped_run_requires_every_bit() {
    // Width prefix 110, 24-bit value, long-run prefix and 11 bits.
    let word = format!("110{:024b}110{:011b}", 100001, 1000);
    let mut data = [0; 6];
    for (i, bit) in word.bytes().enumerate() {
        data[i / 8] |= (bit - b'0') << (7 - i % 8);
    }
    for end in 0..=word.len() {
        let mut b = Bits::new(&data);
        b.end = end;
        assert_eq!(
            coefficient(&mut b, 65536, 2048),
            (end == word.len()).then_some((1004, 100001))
        );
    }
    assert!(literal(&mut Bits::new(&[255; 8])).is_none());
}
#[test]
fn vector_literals_require_complete_magnitudes() {
    // Split into pairs. First pair is (1,1), second pair is split
    // into single codes for 10 and an extended magnitude of 355.
    let word = "01110001100110110011111111";
    let mut data = [0; 4];
    for (i, bit) in word.bytes().enumerate() {
        data[i / 8] |= (bit - b'0') << (7 - i % 8);
    }
    let mut b = Bits::new(&data);
    for end in 0..word.len() {
        b.pos = 0;
        b.end = end;
        assert_eq!(group(&mut b), None);
    }
    b.pos = 0;
    b.end = word.len();
    assert_eq!(group(&mut b), Some([1, 1, 10, 355]));
    assert_eq!(b.pos, b.end);
}
#[test]
fn extended_quantizer_limits() {
    for (prefix, sign) in [(31u16, 1), (32, -1)] {
        let bytes = ((prefix << 10) | (31 << 5) | 3).to_be_bytes();
        let mut b = Bits::new(&bytes);
        assert_eq!(quantizer(&mut b), Some(sign * (prefix as i32 + 34)));
        assert_eq!(b.pos, 16);
        let mut b = Bits::new(&bytes);
        b.end = 15;
        assert_eq!(quantizer(&mut b), None);
    }
    let mut flood = [255; 8];
    flood[0] = 0x7f;
    assert_eq!(quantizer(&mut Bits::new(&flood)), None);
}

fn header() -> Vec<u8> {
    let mut f = vec![0u8; 36];
    for (offset, value) in [
        (0, 0x162u16),
        (2, 1),
        (4, 44100),
        (12, 128),
        (14, 16),
        (16, 18),
        (18, 16),
        (20, 4),
        (32, 64),
    ] {
        f[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    f
}
fn track(fmt: &[u8], data: &[u8]) -> Option<Track> {
    Track::new(fmt, data.len() as u64, &mut Cursor::new(data), 0)
}
fn silence() -> Vec<u8> {
    let mut packet = [0; 128];
    packet[3] = 0x10;
    packet[2] = 1;
    packet.repeat(2)
}
#[test]
fn reject_unsupported_layouts() {
    let fmt = header();
    let data = silence();
    for offset in [2, 12, 14, 16, 18, 20, 32] {
        let mut bad = fmt.clone();
        bad[offset] = 3;
        assert!(track(&bad, &data).is_none());
    }
    assert!(track(&fmt[..35], &data).is_none());
    assert!(track(&fmt, &data[..128]).is_none());
    assert!(track(&fmt, &data[..255]).is_none());
}
#[test]
fn intermediate_packets_must_be_full_and_complete() {
    let mut packets = Vec::new();
    // 11-bit length = 2020. Two full payloads (1007 each)
    // leave six bits before the next frame.
    for (i, carry) in [0, 1007, 6].into_iter().enumerate() {
        let mut bits = format!("{i:04b}00{carry:011b}");
        if i == 0 {
            bits.push_str(&format!("{:011b}", 2020));
        }
        if i == 2 {
            bits.push_str("00000000000010001000000");
        }
        bits.push_str(&"0".repeat(1024 - bits.len()));
        packets.extend(
            bits.as_bytes()
                .chunks(8)
                .map(|chunk| chunk.iter().fold(0u8, |v, b| (v << 1) | (b & 1))),
        );
    }
    let t = track(&header(), &packets).unwrap();
    assert_eq!(t.starts, [(0, 17), (2, 23)]);
    assert!(track(&header(), &packets[..256]).is_none());
    packets[130] ^= 0x80; // one-bit hole in the intermediate packet
    assert!(track(&header(), &packets).is_none());
}
#[test]
fn saturated_tail_requires_both_markers_and_full_intermediate_packets() {
    let mut data = silence();
    data[130] = 0x40;
    data[131] = 0;
    let append = |data: &mut Vec<u8>, carry: u32| {
        let mut packet = [0u8; 128];
        packet[..4].copy_from_slice(&(carry << 15).to_be_bytes());
        data.extend_from_slice(&packet);
    };
    append(&mut data, 1007);
    assert!(track(&header(), &data).is_none());
    append(&mut data, 1024);
    let t = track(&header(), &data).unwrap();
    assert_eq!(t.starts, [(0, 17), (1, 17)]);
    assert!(t.extended_final);
    data.truncate(384);
    for _ in 0..8 {
        append(&mut data, 1007);
    }
    assert!(track(&header(), &data).is_none());
    append(&mut data, 1024);
    assert_eq!(track(&header(), &data).unwrap().starts, t.starts);
    for (offset, mask) in [(130, 1), (258, 0x80), (642, 0x80), (1409, 1)] {
        data[offset] ^= mask;
        assert!(track(&header(), &data).is_none());
        data[offset] ^= mask;
    }
}
#[test]
fn saturated_tail_has_a_bounded_assembly_buffer() {
    let mut data = silence();
    data[130] = 0x40;
    data[131] = 0;
    let mut packet = [0u8; 128];
    packet[..4].copy_from_slice(&(1007u32 << 15).to_be_bytes());
    data.extend(packet.repeat(MAX_GROUP_BITS / 1007));
    packet[..4].copy_from_slice(&(1024u32 << 15).to_be_bytes());
    data.extend(packet);
    assert!(track(&header(), &data).is_none());
}
#[test]
fn distinguish_zero_fill_from_a_split_length() {
    // Two 1007-bit payloads leave three zeros after a 2011-bit frame.
    // A positive carry completes a 17-bit frame starting in those
    // three bits. With no carry its prefix starts in packet three.
    for (carry, offset) in [(14, (1, 1021)), (0, (2, 17))] {
        let mut packets = Vec::new();
        for (i, count) in [0, 1004, carry].into_iter().enumerate() {
            let mut bits = format!("{i:04b}00{count:011b}");
            match i {
                0 => bits.push_str(&format!("{:011b}", 2011)),
                2 if carry == 0 => bits.push_str(&format!("{:011b}", 17)),
                2 => bits.push_str(&format!("{:08b}", 17)),
                _ => {}
            }
            bits.push_str(&"0".repeat(1024 - bits.len()));
            packets.extend(
                bits.as_bytes()
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|chunk| chunk.iter().fold(0u8, |v, b| (v << 1) | (b & 1))),
            );
        }
        let t = track(&header(), &packets).unwrap();
        assert_eq!(t.starts, [(0, 17), offset]);
    }
}

#[test]
fn reject_orphaned_or_inconsistent_continuations() {
    let mut data = silence();
    data[2] = 0x40; // 1024 bits, only 1007 available
    data[3] = 0;
    assert!(track(&header(), &data).is_none());
    data[129] = 8;
    data[130] = 0x80; // 17 continuation bits
    let t = track(&header(), &data);
    assert!(t.is_none()); // still only one frame
    data.extend_from_slice(&silence()[..128]);
    // All-zero fill between the continuation and a fresh packet.
    assert_eq!(track(&header(), &data).unwrap().starts, [(0, 17), (2, 17)]);
    data[255] = 1;
    assert!(track(&header(), &data).is_none());
    data[255] = 0;
    data[133] = 0x88; // 17-bit frame starting 34 bits into packet two
    assert!(track(&header(), &data).is_some());
    data[130] = 0;
    assert!(track(&header(), &data).is_none());
}
#[test]
fn low_rate_payload_bounds() {
    // Direct lengths 1..3, zero-width escape, then a nine-bit field
    // specifying 394 payload bits. Keep the following marker untouched.
    for (prefix, count) in [
        ("01", 1),
        ("10", 2),
        ("11", 3),
        ("000000", 1),
        ("001001110001001", 394),
    ] {
        let encoded = format!("{prefix}{}1", "0".repeat(count));
        let mut bytes = vec![0u8; encoded.len().div_ceil(8)];
        for (i, v) in encoded.bytes().enumerate() {
            bytes[i / 8] |= (v - b'0') << (7 - i % 8);
        }
        for end in 0..encoded.len() - 1 {
            let mut bits = Bits::new(&bytes);
            bits.end = end;
            assert!(extension(&mut bits).is_none());
        }
        let mut bits = Bits::new(&bytes);
        extension(&mut bits).unwrap();
        assert_eq!(bits.pos, encoded.len() - 1);
        assert_eq!(bits.flag(), Some(true));
    }
}

#[test]
fn frame_bounds_and_unsupported_tools() {
    let data = silence();
    let check = |d: &[u8]| {
        let t = track(&header(), d)?;
        let mut bits = Bits::new(&d[..128]);
        bits.skip(17)?;
        t.frame(bits)
    };
    assert!(
        check(&data)
            .unwrap()
            .planes
            .iter()
            .flatten()
            .flatten()
            .all(|x| *x == 0.)
    );
    for bit in [4, 32] {
        let mut marked = data.clone();
        marked[bit / 8] ^= 128 >> (bit % 8);
        assert!(check(&marked).is_some(), "{bit}");
    }
    for bit in [6, 17, 27, 28, 29, 30, 31, 33] {
        let mut bad = data.clone();
        bad[bit / 8] ^= 128 >> (bit % 8);
        assert!(check(&bad).is_none(), "{bit}");
    }
}

#[test]
fn open_index_discards_only_the_incomplete_tail() {
    let mut packets = silence();
    let complete = track(&header(), &packets).unwrap();
    let mut partial = [0u8; 128];
    // A saturated length announces more data than fits in this packet.
    partial[2] = 0x40;
    packets.extend_from_slice(&partial);
    assert!(track(&header(), &packets).is_none());
    let available = Track::known(
        &header(),
        packets.len() as u64,
        &mut Cursor::new(&packets),
        0,
        true,
    )
    .unwrap();
    assert_eq!(available.starts, complete.starts);
    assert_eq!(available.count(), complete.count());
    assert_eq!(available.trims, complete.trims);
}
