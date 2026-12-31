//! Bit-exact AAC syntax boundaries and channel side information.

use super::*;

const LC: Context = Context {
    idx: 4,
    object: 2,
    frame: 1024,
};

fn packed(text: &str) -> (Vec<u8>, usize) {
    let bits: Vec<_> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut bytes = vec![0; bits.len().div_ceil(8)];
    for (i, &bit) in bits.iter().enumerate() {
        bytes[i / 8] |= (bit - b'0') << (7 - i % 8);
    }
    (bytes, bits.len())
}

fn channel(text: &str) -> Option<Channel> {
    let (data, end) = packed(text);
    let mut r = Bits {
        data: &data,
        pos: 0,
        end,
    };
    let parsed = Channel::parse(&mut r, LC, None, &mut 0)?;
    assert_eq!(r.pos, end);
    Some(parsed)
}

#[test]
fn reject_invalid_sections_short_pulses_and_filter_orders() {
    for section in ["1100 00001", "0000 00000", "0000 00010"] {
        let text = format!("01100100 0000 000001 0 {section} 000");
        assert!(channel(&text).is_none());
    }
    assert!(channel("01100100 0100 0000 1111111 100").is_none());
    assert!(channel("01100100 0000 000000 0 01 01 0 000001 10101").is_none());
}

#[test]
fn noise_and_compressed_reverse_filter_consume_exact_bits() {
    let noise = channel("01011010 0000 000001 0 1101 00001 100000000 000").unwrap();
    assert_eq!(noise.gain, [1.]);
    let power: f64 = noise.x.iter().map(|x| x * x).sum();
    assert!((power - 1.).abs() < 1e-12);
    let data = "01100100 0000 000001 0 0000 00001 01 01 0 111111 00001 11 11";
    assert!(channel(data).is_none());
    let parsed = channel(&format!("{data} 0")).unwrap();
    let f = &parsed.filters[0];
    assert!(f.reverse);
    assert_eq!((f.start, f.end), (0, parsed.w.edges[1]));
    assert_eq!(f.lpc, [(-PI / 9.).sin()]);
}

#[test]
fn end_marker_and_zero_padding_are_required_for_extent() {
    let mono = "000 0000 01100100 0000 000000 0 000";
    let extent = |end: &str| {
        let (data, _) = packed(&format!("{mono} {end}"));
        Decoder::default().extent(&data, (4, 1))
    };
    assert_eq!(extent("111"), Some(4));
    // The end marker above is byte-aligned. A zero-byte fill element
    // moves the next marker back one bit and leaves one padding bit.
    assert_eq!(extent("111 1"), Some(4));
    assert_eq!(extent("110 0000 111 0"), Some(5));
    assert_eq!(extent("110 0000 111 1"), None);
    assert_eq!(extent(""), None);
    assert_eq!(extent(&format!("{mono} 111")), None);
}
