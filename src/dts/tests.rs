//! DTS stream layout, differential checks and extension tests.

use super::*;
use crate::{Media, codec_tests::fixture};
use std::f64::consts::TAU;
/// Two tones at 8 kHz from the encoder of FFmpeg.
fn stream() -> Vec<u8> {
    fixture(include_str!("../../tests/fixtures/short.dts.b64"))
}
/// Amplitude of a frequency in one channel.
fn level(m: &Media, channel: usize, f: f64) -> f64 {
    let x = &m.samples[512..1712];
    let sum = |turn: f64| {
        let wave = |i: usize| (TAU * (f * i as f64 / m.rate as f64 + turn)).cos();
        let list = x.iter().enumerate();
        list.map(|(i, s)| s[channel] as f64 * wave(i)).sum::<f64>()
    };
    sum(0.).hypot(sum(0.25)) * 2. / x.len() as f64
}
/// Fourteen bits of a stream in each word of sixteen.
fn narrow(b: &[u8]) -> Vec<u8> {
    let bit = |i: usize| b.get(i / 8).map_or(0, |v| v >> (7 - i % 8) & 1) as i16;
    let word = |i: usize| (0..14).fold(0, |v, k| v << 1 | bit(14 * i + k)) << 2 >> 2;
    let words = (0..(b.len() * 8).div_ceil(14)).map(word);
    words.flat_map(i16::to_be_bytes).collect()
}
fn swap(b: &[u8]) -> Vec<u8> {
    b.chunks(2).flat_map(|w| w.iter().rev()).copied().collect()
}
fn wave(data: &[u8]) -> Vec<u8> {
    let mut b = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data"
        .to_vec();
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}
fn encodings(b: &[u8], size: usize) -> [Vec<u8>; 5] {
    let mut narrowed = vec![];
    let mut padded = vec![];
    for f in b.chunks(size) {
        narrowed.extend(narrow(f));
        // As long as the samples in whose place it is.
        padded.extend(swap(f));
        padded.resize(padded.len().next_multiple_of(2048), 0)
    }
    let little = swap(&narrowed);
    [
        swap(b),
        narrowed,
        wave(&[&little[..], &[0; 2]].concat()),
        little,
        wave(&padded),
    ]
}

#[test]
fn tones_in_every_order_of_bytes() {
    let b = stream();
    let info = header(&b).unwrap();
    assert_eq!((info.rate, info.samples), (8000, 512));
    let m = Media::decode(&b).unwrap();
    assert_eq!((m.rate, m.samples.len()), (8000, b.len() / info.size * 512));
    for (channel, f, want) in [(0, 440., 0.4), (1, 660., 0.3)] {
        assert!((level(&m, channel, f) - want).abs() < 0.01);
        assert!(level(&m, 1 - channel, f) < 0.01);
    }
    for b in encodings(&b, info.size) {
        let other = Media::decode(&b).unwrap();
        let wrong = other
            .samples
            .iter()
            .zip(&m.samples)
            .position(|v| v.0 != v.1);
        assert_eq!(
            (other.samples.len(), wrong),
            (m.samples.len(), None),
            "{:x?}",
            &b[..4]
        )
    }
}
#[derive(Default)]
struct Writer(Vec<bool>);
impl Writer {
    fn put(&mut self, n: usize, v: usize) -> &mut Self {
        self.0
            .extend((0..n).rev().map(|i| v.unbounded_shr(i as u32) & 1 > 0));
        self
    }
    fn bytes(&self) -> Vec<u8> {
        let byte = |b: &[bool]| (0..8).fold(0, |v, i| v << 1 | *b.get(i).unwrap_or(&false) as u8);
        self.0.chunks(8).map(byte).collect()
    }
    /// Whole bytes with a checksum of those after the first `from`.
    fn checked(&self, from: usize) -> Vec<u8> {
        let mut b = self.bytes();
        b.extend(bits::crc(&b[from..]).to_be_bytes());
        b
    }
}
fn folded(v: i32) -> usize {
    (v << 1 ^ v >> 31) as usize
}
fn lossless_samples(samples: &[[i32; 2]; 512]) -> Vec<u8> {
    let mut data = Writer::default();
    // One segment: coding of both channels and the size of their numbers.
    data.put(4, 0b0100);
    data.put(4, 0).put(4, 5).put(4, 0).put(4, 15);
    let mut last = 0;
    for s in samples {
        let v = folded(s[0] - last);
        last = s[0];
        data.put(v >> 5, 0).put(1, 1).put(5, v & 31);
    }
    for s in samples {
        data.put(16, folded(s[1]));
    }
    data.bytes()
}

fn lossless_body(data: Vec<u8>) -> Vec<u8> {
    let mut set = Writer::default();
    set.put(10, 10).put(4, 1).put(2, 3).put(5, 15).put(5, 15);
    // 48 kHz, a primary set for left and right.
    set.put(4, 12).put(4, 0).put(4, 0b1011).put(4, 6);
    // No pairs, no adaptive prediction, one channel with differences.
    set.put(1, 0).put(8, 0).put(4, 0b0100);
    set.put(set.0.len().next_multiple_of(8) - set.0.len(), 0);
    while set.0.len() < 72 {
        set.put(8, 0);
    }
    let set = set.checked(0);
    let mut sizes = Writer::default();
    sizes.put(16, data.len() - 1);
    let sizes = sizes.checked(0);
    let mut frame = Writer::default();
    frame.put(32, 0x41a29547).put(4, 0).put(8, 15).put(5, 15);
    frame.put(16, 16 + set.len() + sizes.len() + data.len() - 1);
    frame.put(4, 0).put(4, 0).put(4, 9).put(5, 15);
    frame.put(2, 0).put(1, 0).put(5, 3);
    while frame.0.len() < 112 {
        frame.put(1, 0);
    }
    [frame.checked(4), set, sizes, data].concat()
}

/// A lossless frame of two channels with 16 bits and no core. The first
/// has differences in Rice codes, the second plain numbers.
fn lossless(samples: &[[i32; 2]; 512]) -> Vec<u8> {
    let body = lossless_body(lossless_samples(samples));
    let mut head = Writer::default();
    head.put(32, 0x64582025).put(8, 0).put(2, 0).put(1, 0);
    head.put(8, 31).put(16, 32 + body.len() - 1);
    // 512 samples at 48 kHz, one program with one asset.
    head.put(1, 1).put(5, 0b10000).put(1, 0);
    head.put(6, 0).put(1, 1).put(8, 0).put(1, 0);
    head.put(16, body.len() - 1);
    // 16 bits, 48 kHz, two channels at loudspeakers left and right.
    head.put(9, 12).put(3, 0).put(3, 0).put(5, 15).put(4, 12);
    head.put(8, 1).put(2, 3).put(2, 0).put(4, 2).put(3, 0);
    // Neither range control nor normalisation. Only lossless data.
    head.put(2, 0).put(2, 1).put(16, body.len() - 1).put(4, 0);
    while head.0.len() < 240 {
        head.put(1, 0);
    }
    [head.checked(5), body].concat()
}
fn noise() -> [[i32; 2]; 512] {
    let mut seed = 7u32;
    std::array::from_fn(|i| {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
        let i = i as i32;
        [(i % 50 - 25).pow(3) / 8, (seed >> 16) as i32 - 32768]
    })
}
#[test]
fn lossless_samples_are_exact() {
    let want = noise();
    let b = lossless(&want);
    assert_eq!(
        sync(&b),
        Some(Info {
            rate: 48000,
            size: b.len(),
            samples: 512
        })
    );
    let a = about(&b).unwrap();
    assert_eq!((a.name, a.rate), ("DTS-HD Master Audio", 48000));
    assert_eq!((a.channels, a.low, a.depth), (2, false, 16));
    let m = Media::decode(&b.repeat(3)).unwrap();
    assert_eq!((m.rate, m.samples.len()), (48000, 1536));
    for (s, w) in m.samples.iter().zip(want.iter().cycle()) {
        assert_eq!(s.map(|v| (v * 32768.) as i32), *w);
    }
}
/// Neither a panic nor a lasting effect on later frames.
fn hurt(good: &[u8], step: usize) {
    let mut want = Pcm::default();
    for _ in 0..2 {
        let mut d = Decoder::default();
        want.clear();
        d.frame(good, &mut want).unwrap()
    }
    let mut d = Decoder::default();
    let mut out = Pcm::default();
    for i in (0..good.len() * 8).step_by(step) {
        let mut b = good.to_vec();
        b[i / 8] ^= 1 << (i % 8);
        out.clear();
        d.frame(&b, &mut out);
        d.frame(&b[..i / 8], &mut out);
        about(&b);
    }
    d.reset();
    out.clear();
    d.frame(good, &mut out).unwrap();
    assert!(out == want)
}
#[test]
fn damage_is_harmless() {
    let b = stream();
    let n = header(&b).unwrap().size;
    hurt(&b[n..2 * n], 1);
    hurt(&lossless(&noise()), 7);
}
fn express_packet(rate: u8, mask: u8, random: &mut impl FnMut() -> u32) -> Vec<u8> {
    let ids = [
        0x0a, 0x16, 0x11, 0x13, 0x15, 0x30, 0x31, 0x32, 0x40, 0x41, 0x42, 0x50, 0x51, 0x52, 0x60,
        0x61, 0x62,
    ];
    let mut b = vec![
        0x0a, 0x80, 0x19, 0x21, 2, rate, mask, 0, 0, 8, 0x16, 0, 0, 200, 0, 200,
    ];
    let mut body = vec![];
    for id in ids {
        let n = random() as usize;
        body.extend([id, n as u8]);
        body.extend((0..n).map(|_| random() as u8))
    }
    b.push(0x86);
    b.extend((body.len() as u16).to_be_bytes());
    b.extend(body);
    b
}
/// The low bit rate coder with a valid header and arbitrary contents.
#[test]
fn random_express_is_harmless() {
    let mut seed = 1u32;
    let mut random = || {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
        seed >> 24
    };
    let mut d = express::Express::default();
    for round in 0..300 {
        let mask = [15, 6, 1, 7][round / 8 % 4];
        // 48 and 24 kHz.
        let rate = [12, 11][round / 32 % 2];
        let b = express_packet(rate, mask, &mut random);
        let s = d.read(&b).unwrap();
        // The low frequency channel needs 48 kHz.
        let count = [5, 4, 1, 5][round / 8 % 4] + usize::from(rate == 12);
        assert_eq!(s.channels.len(), count);
        assert!(
            s.channels
                .iter()
                .all(|c| c.1.len() == 2048 << (rate == 12) as usize)
        )
    }
}

#[test]
fn damaged_core_clears_lossless_and_filter_state_before_new_frame() {
    let mut d = Decoder::default();
    let b = lossless(&noise());
    assert!(d.decode(&b).is_some());
    assert!(d.exact);
    d.warm = true;
    assert!(d.decode(&stream()[..6]).is_none());
    assert!(!d.exact && !d.warm && !d.lone);
    assert!(d.core.header.is_none());
    assert!(d.decode(&b).is_some());
    assert!(d.exact);
}
