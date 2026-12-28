// DTS and DTS-HD, ETSI TS 102 114. A frame has a core, extensions of it and
// perhaps a lossless part that refines or replaces the core.
mod bits;
mod core;
mod express;
mod lossless;
mod substream;
mod synth;
mod tables;
use crate::{
    bits::Bits,
    mix::{self, Speaker},
};
use std::borrow::Cow;
/// Speakers of the WAVE order for each bit of a DTS mask.
const SPEAKERS: [Speaker; 28] = [
    2, 0, 1, 9, 10, 3, 8, 4, 5, 9, 10, 6, 7, 12, 13, 14, 3, 6, 7, 11, 12, 14, 16, 15, 17, 8, 4, 5,
];
/// Speakers of the masks for front channels at the sides, where the usual
/// surround channels are behind the listener.
const WIDE: [Speaker; 28] = {
    let mut v = SPEAKERS;
    (v[3], v[4], v[17], v[18]) = (4, 5, 9, 10);
    v
};
fn speakers(s: &core::Sound) -> &'static [Speaker; 28] {
    let mask = s.channels.iter().fold(0u32, |m, c| m | 1 << c.0);
    if mask & !(1 << 5) == 0x6001f {
        &WIDE
    } else {
        &SPEAKERS
    }
}
/// A frame as far as its headers describe it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Info {
    /// Rate of the core, or of a lossless stream without one.
    pub rate: usize,
    /// Bytes in the stream.
    pub size: usize,
    pub samples: usize,
}
/// The four ways to store the sync word of the core.
fn order(b: &[u8]) -> Option<Order> {
    Some(match *b.get(..6)? {
        [0x7f, 0xfe, 0x80, 0x01, ..] => Order::Big,
        [0xfe, 0x7f, 0x01, 0x80, ..] => Order::Little,
        [0x1f, 0xff, 0xe8, 0x00, 0x07, x] if x >= 0xf0 => Order::Big14,
        [0xff, 0x1f, 0x00, 0xe8, x, 0x07] if x >= 0xf0 => Order::Little14,
        _ => return None,
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Order {
    Big,
    Little,
    /// Fourteen bits in each word of sixteen.
    Big14,
    Little14,
}
/// The same data in 16 bit words, highest byte first.
fn convert(b: &[u8]) -> Cow<'_, [u8]> {
    let order = match order(b) {
        None | Some(Order::Big) => return Cow::Borrowed(b),
        Some(o) => o,
    };
    let words = b.chunks_exact(2).map(|w| match order {
        Order::Big14 => u16::from_be_bytes([w[0], w[1]]),
        _ => u16::from_le_bytes([w[0], w[1]]),
    });
    if order == Order::Little {
        return words.flat_map(u16::to_be_bytes).collect();
    }
    let mut out = Vec::with_capacity(b.len());
    let (mut held, mut n) = (0u32, 0);
    for w in words {
        held = held << 14 | w as u32 & 0x3fff;
        n += 14;
        while n >= 8 {
            n -= 8;
            out.push((held >> n) as u8)
        }
    }
    if n > 0 {
        out.push((held << (8 - n)) as u8)
    }
    Cow::Owned(out)
}
/// Bytes behind a frame that show whether it goes on.
pub(crate) const HEAD: usize = 28;
/// The frame of a core that begins here.
pub(crate) fn header(b: &[u8]) -> Option<Info> {
    let order = order(b)?;
    let head = convert(&b[..b.len().min(HEAD)]);
    let h = core::Header::read(&mut Bits::new(&head))?;
    let size = match order {
        Order::Big => h.size,
        Order::Little => h.size.next_multiple_of(2),
        _ => (h.size * 8).div_ceil(14) * 2,
    };
    Some(Info {
        rate: h.rate as usize,
        size,
        samples: h.samples(),
    })
}
/// The frame of a stream without a core. Not all of them describe the stream,
/// so that rate and samples may be zero.
fn coreless(b: &[u8]) -> Option<Info> {
    let (size, _) = substream::size(b)?;
    let mut fixed = substream::Fixed::default();
    let length = substream::duration(b).unwrap_or(0.);
    // The description is within the header, which may be all there is.
    let rate = match substream::read(b, &mut fixed) {
        _ if length == 0. => 0,
        Some(_) if fixed.rate > 0 => fixed.rate as usize,
        _ => 48000,
    };
    Some(Info {
        rate,
        size,
        samples: (length * rate as f64).round() as usize,
    })
}
/// Whether a frame with a core begins here.
pub(crate) fn cored(b: &[u8]) -> bool {
    order(b).is_some()
}
/// The frame at this position, of either kind.
pub(crate) fn sync(b: &[u8]) -> Option<Info> {
    header(b).or_else(|| coreless(b))
}
/// What a frame tells about its stream.
pub(crate) struct About {
    pub name: &'static str,
    pub rate: usize,
    /// All channels, and whether one of them is for low frequencies.
    pub channels: usize,
    pub low: bool,
    /// Bits of the source or zero.
    pub depth: usize,
}
/// Describes a frame, of which only the beginning may be there.
pub(crate) fn about(b: &[u8]) -> Option<About> {
    let b = convert(b);
    let head = order(&b).and_then(|_| core::Header::read(&mut Bits::new(&b)));
    let rest = match &head {
        Some(h) => b.get(h.size.next_multiple_of(4)..).unwrap_or_default(),
        None => &b,
    };
    let mut fixed = substream::Fixed::default();
    let asset = substream::read(rest, &mut fixed).unwrap_or_default();
    if asset.lossless.is_some() {
        return Some(About {
            name: "DTS-HD Master Audio",
            rate: fixed.rate as usize,
            channels: fixed.channels,
            low: fixed.low || head.is_some_and(|h| h.mask() >> core::LFE & 1 > 0),
            depth: fixed.depth,
        });
    }
    let mut d = Decoder::default();
    let s = d.decode(&b)?;
    let (more, wide) = d.core.extensions();
    let name = if head.is_none() {
        "DTS Express"
    } else if asset.bits.is_some() || asset.more.is_some() || asset.bands.is_some() {
        "DTS-HD High Resolution Audio"
    } else if wide {
        "DTS 96/24"
    } else if more {
        "DTS-ES"
    } else {
        "DTS"
    };
    Some(About {
        name,
        rate: s.rate as usize,
        channels: s.channels.len(),
        low: s.get(core::LFE).is_some(),
        depth: match head {
            Some(h) if fixed.depth == 0 => h.depth,
            _ => fixed.depth,
        },
    })
}
#[derive(Default)]
pub(crate) struct Decoder {
    core: core::Core,
    fixed: substream::Fixed,
    lossless: lossless::Lossless,
    express: express::Express,
    /// The previous frame had a core whose filters now have their history.
    warm: bool,
    /// The previous frame was lossless.
    exact: bool,
    /// The frame has only what refines a core.
    lone: bool,
    /// Rate of the output, set by the first frame.
    rate: usize,
}
impl Decoder {
    /// The output rate, once a frame has been decoded.
    pub fn rate(&self) -> Option<usize> {
        Some(self.rate).filter(|&r| r > 0)
    }
    /// Finds the highest rate among some packets.
    pub fn start(first: &[Vec<u8>]) -> Option<Self> {
        let mut d = Self::default();
        let mut rate = None;
        for b in first {
            d.rate = 0;
            let _ = d.frame(b, &mut vec![]);
            rate = rate.max(d.rate())
        }
        d.rate = rate?;
        d.reset();
        Some(d)
    }
    /// Samples of a packet at the output rate, as far as its header tells.
    pub fn length(&self, b: &[u8]) -> Option<usize> {
        let info = sync(b).filter(|i| i.rate > 0)?;
        Some(info.samples * self.rate / info.rate)
    }
    /// Forget the past but not the output rate.
    pub fn reset(&mut self) {
        *self = Self {
            rate: self.rate,
            ..Self::default()
        }
    }
    pub fn frame(&mut self, data: &[u8], out: &mut Vec<[f32; 2]>) -> Option<()> {
        let data = convert(data);
        let mut b = &data[..];
        let from = out.len();
        // Most packets hold one frame, perhaps with padding.
        while let Some(n) = whole(b) {
            let n = n.min(b.len());
            match self.decode(&b[..n]) {
                Some(s) => self.mix(&s, out),
                // A stream may be cut between the core of a frame and the
                // rest, which means nothing on its own.
                None if self.lone => {
                    let n = self.length(b).filter(|&n| n > 0)?;
                    out.resize(out.len() + n, [0.; 2])
                }
                None => return None,
            }
            b = &b[n..];
            while b.first() == Some(&0) {
                b = &b[1..]
            }
        }
        (out.len() > from).then_some(())
    }
    /// The parts of one frame.
    fn decode(&mut self, data: &[u8]) -> Option<core::Sound> {
        self.lone = false;
        let warm = std::mem::take(&mut self.warm);
        let exact = std::mem::take(&mut self.exact);
        let mut has_core = false;
        let mut rest = data;
        if order(data).is_some() {
            if self.core.read(data).is_none() {
                self.core.clear();
                self.lossless.clear();
                return None;
            }
            has_core = true;
            let n = self.core.header.as_ref()?.size.next_multiple_of(4);
            rest = data.get(n..).unwrap_or_default();
        }
        let asset = substream::read(rest, &mut self.fixed);
        let part = |r: &Option<std::ops::Range<usize>>| rest.get(r.clone()?);
        // Only the first substream belongs to this program.
        let asset = asset.unwrap_or_default();
        let refined = [&asset.lossless, &asset.bands, &asset.more, &asset.bits];
        self.lone = !has_core && refined.iter().any(|r| r.is_some());
        let mut lossless = false;
        let mut skip = false;
        if let Some(data) = part(&asset.lossless) {
            let source = lossless::Source {
                data,
                sync: asset.sync,
                stream: asset.stream,
                placed: self.fixed.placed,
            };
            match self.lossless.read(&source) {
                Ok(()) => lossless = true,
                Err(lossless::Failure::Late) if exact && has_core && self.lossless.layers() > 0 => {
                    (lossless, skip) = (true, true)
                }
                Err(e) => self.lone &= matches!(e, lossless::Failure::Late),
            }
        }
        if has_core {
            let bands = (!lossless).then(|| part(&asset.bands));
            self.core
                .extend(data, part(&asset.more), part(&asset.bits), bands)
        }
        if lossless {
            let core = if has_core {
                let double = self.lossless.rate() == 96000
                    && self.core.header.as_ref().is_some_and(|h| h.rate == 48000);
                skip |= !warm && self.lossless.dependent() && self.lossless.layers() > 1;
                self.warm = true;
                Some(self.core.filter(double, true)?)
            } else {
                None
            };
            if let Some(sound) = self.lossless.finish(core.as_ref(), skip) {
                self.exact = true;
                return Some(sound);
            }
            let mut sound = core?;
            self.core.separate(&mut sound)?;
            return Some(sound);
        }
        if !has_core {
            let sound = self.express.read(part(&asset.express)?)?;
            return Some(sound);
        }
        let mut sound = self.core.filter(false, asset.lossless.is_some())?;
        self.warm = true;
        self.core.separate(&mut sound)?;
        Some(sound)
    }
    fn mix(&mut self, s: &core::Sound, out: &mut Vec<[f32; 2]>) {
        let list = &s.channels;
        let table = speakers(s);
        let speakers: Vec<_> = list
            .iter()
            .map(|c| table.get(c.0 as usize).copied().unwrap_or(mix::NONE))
            .collect();
        let weights = mix::weights(&speakers);
        let scale = 1. / (1 << 23) as f32;
        let n = list.first().map_or(0, |c| c.1.len());
        let from = out.len();
        out.resize(from + n, [0.; 2]);
        for ((_, x), w) in list.iter().zip(weights) {
            let w = w.map(|w| w * scale);
            if w == [0.; 2] {
                continue;
            }
            for (out, &v) in out[from..].iter_mut().zip(x) {
                out[0] += v as f32 * w[0];
                out[1] += v as f32 * w[1]
            }
        }
        let rate = s.rate as usize;
        if self.rate == 0 {
            self.rate = rate
        }
        if self.rate != rate {
            let new = fit(&out[from..], rate, self.rate);
            out.truncate(from);
            out.extend(new)
        }
    }
}
/// Bytes of the frame that begins here with all its extensions, as far as
/// they show in the data.
pub(crate) fn whole(b: &[u8]) -> Option<usize> {
    let mut last = None;
    let mut n = match order(b) {
        Some(_) => {
            let n = header(b)?.size;
            // Extensions begin at a multiple of four bytes.
            let next = n.next_multiple_of(4);
            match b.get(next..).and_then(substream::size) {
                Some(_) => next,
                None => return Some(n),
            }
        }
        None => 0,
    };
    // Further substreams of the same frame have higher numbers.
    while let Some((more, _)) = b.get(n..).and_then(substream::size)
        && last.is_none_or(|i| substream::index(&b[n..]) > i)
    {
        last = Some(substream::index(&b[n..]));
        n += more
    }
    Some(n).filter(|&n| n > 0)
}
/// Frames without an extension that others have run at a fraction of the rate.
fn fit(x: &[[f32; 2]], from: usize, to: usize) -> Vec<[f32; 2]> {
    let n = x.len() * to / from.max(1);
    (0..n)
        .map(|i| {
            let at = i as f64 * from as f64 / to as f64;
            let k = at as usize;
            let part = (at - k as f64) as f32;
            let (a, b) = (x[k], x[(k + 1).min(x.len() - 1)]);
            [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part]
        })
        .collect()
}
#[cfg(test)]
mod tests {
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
        let mut b =
            b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data"
                .to_vec();
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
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
        let mut narrowed = vec![];
        let mut padded = vec![];
        for f in b.chunks(info.size) {
            narrowed.extend(narrow(f));
            // As long as the samples in whose place it is.
            padded.extend(swap(f));
            padded.resize(padded.len().next_multiple_of(2048), 0)
        }
        let little = swap(&narrowed);
        for b in [
            swap(&b),
            narrowed,
            wave(&[&little[..], &[0; 2]].concat()),
            little,
            wave(&padded),
        ] {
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
            let byte =
                |b: &[bool]| (0..8).fold(0, |v, i| v << 1 | *b.get(i).unwrap_or(&false) as u8);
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
    /// A lossless frame of two channels with 16 bits and no core. The first
    /// has differences in Rice codes, the second plain numbers.
    fn lossless(samples: &[[i32; 2]; 512]) -> Vec<u8> {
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
        let data = data.bytes();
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
        let body = [frame.checked(4), set, sizes, data].concat();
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
        let mut want = vec![];
        for _ in 0..2 {
            let mut d = Decoder::default();
            want.clear();
            d.frame(good, &mut want).unwrap()
        }
        let mut d = Decoder::default();
        let mut out = vec![];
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
    /// The low bit rate coder with a valid header and arbitrary contents.
    #[test]
    fn random_express_is_harmless() {
        let mut seed = 1u32;
        let mut random = || {
            seed = seed.wrapping_mul(69069).wrapping_add(1);
            seed >> 24
        };
        let mut d = express::Express::default();
        let ids = [
            0x0a, 0x16, 0x11, 0x13, 0x15, 0x30, 0x31, 0x32, 0x40, 0x41, 0x42, 0x50, 0x51, 0x52,
            0x60, 0x61, 0x62,
        ];
        for round in 0..300 {
            let mask = [15, 6, 1, 7][round / 8 % 4];
            // 48 and 24 kHz.
            let rate = [12, 11][round / 32 % 2];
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
}
