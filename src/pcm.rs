// Uncompressed and ADPCM sound: WAVE, RF64, Wave64, AIFF, AIFF-C and Sun
// audio. Parsing works on any reader so that whole files and streams agree.
use crate::{LIMIT, Media, Pcm, be, le, mix, mix::Speaker, short, wave_format};
use std::io::{Read, Seek, SeekFrom};

/// Sample layout of one interleaved frame or of one ADPCM block.
#[derive(Clone, Debug)]
pub(super) struct Format {
    pub rate: usize,
    channels: usize,
    /// Bytes per sample. Narrower samples are left-justified in them.
    size: usize,
    tag: usize,
    big: bool,
    weights: Vec<mix::Gains>,
    /// Bytes and sample frames read at once.
    pub stride: usize,
    pub unit: usize,
    /// The first half of a packet is the left channel.
    split: bool,
}
const MS: usize = 2;
const IMA: usize = 17;
/// QuickTime's IMA variant, one 34-byte packet per channel.
const QT: usize = 0x10011;
/// Samples of 24 bits with four flags on both sides.
const AES: usize = 0x10012;
impl Format {
    pub fn new(
        rate: usize,
        bits: usize,
        tag: usize,
        big: bool,
        speakers: &[Speaker],
    ) -> Option<Self> {
        let channels = speakers.len();
        if !(1..=64).contains(&channels)
            || !(1..=1536000).contains(&rate)
            || !matches!(
                (tag, bits),
                (1, 8 | 16 | 24 | 32 | 64) | (3, 32 | 64) | (6 | 7, 8)
            )
        {
            return None;
        }
        Some(Self {
            rate,
            channels,
            size: bits / 8,
            tag,
            big,
            weights: mix::weights(speakers),
            stride: bits / 8 * channels,
            unit: 1,
            split: false,
        })
    }
    /// Two of several interleaved channels.
    pub fn pair(
        rate: usize,
        bits: usize,
        tag: usize,
        big: bool,
        channels: usize,
        first: usize,
    ) -> Option<Self> {
        let mut f = Self::new(rate, bits, tag, big, &mix::mask_order(0, channels))?;
        f.weights = vec![mix::Gains::default(); channels];
        f.weights.get_mut(first)?[0] = 1.;
        match f.weights.get_mut(first + 1) {
            Some(w) => w[1] = 1.,
            None => f.weights[first][1] = 1.,
        }
        Some(f)
    }
    /// Two of the eight channels in the words of AES3, SMPTE ST 331.
    pub fn digital(rate: usize, first: usize) -> Option<Self> {
        let mut f = Self::pair(rate, 32, 1, false, 8, first)?;
        f.tag = AES;
        Some(f)
    }
    /// Packets hold the left and then the right channel.
    pub fn split(mut self) -> Self {
        self.split = true;
        self.stride *= 2;
        self
    }
    fn adpcm(rate: usize, tag: usize, stride: usize, speakers: &[Speaker]) -> Option<Self> {
        let c = speakers.len();
        let unit = match tag {
            MS => stride.checked_sub(7 * c)? * 2 / c + 2,
            QT => 64,
            _ => stride.checked_sub(4 * c)? / (4 * c) * 8 + 1,
        };
        if !(1..=2).contains(&c) && tag == MS || c > 8 || stride > 65536 {
            return None;
        }
        let mut f = Self::new(rate, 16, 1, false, speakers)?;
        f.tag = tag;
        f.stride = stride;
        f.unit = unit;
        Some(f)
    }
    /// QuickTime's variant of IMA ADPCM.
    pub fn quicktime(rate: usize, speakers: &[Speaker]) -> Option<Self> {
        Self::adpcm(rate, QT, 34 * speakers.len(), speakers)
    }
    /// A WAVEFORMATEX structure with an uncompressed or ADPCM payload.
    pub fn wave(raw: &[u8]) -> Option<Self> {
        let format = wave_format(raw)?;
        let f = format.as_ref();
        let (tag, channels) = (short(f, 0)?, short(f, 2)?);
        let (rate, stride) = (le(f, 4)?, short(f, 12)?);
        if !(1..=64).contains(&channels) {
            return None;
        }
        let mask = if short(raw, 0)? == 0xfffe {
            le(raw, 20)?
        } else {
            0
        };
        let speakers = mix::mask_order(mask, channels);
        if matches!(tag, MS | IMA) {
            return Self::adpcm(rate, tag, stride, &speakers);
        }
        // The container size follows from the block size, not the precision.
        let bits = match short(f, 14)? {
            bits if stride == 0 || !stride.is_multiple_of(channels) => bits.next_multiple_of(8),
            bits if bits > stride / channels * 8 => return None,
            _ => stride / channels * 8,
        };
        Self::new(rate, bits, tag, false, &speakers)
    }
    /// Append every complete frame or block of `data`.
    pub fn decode(&self, data: &[u8], out: &mut Pcm) -> Option<()> {
        if out.len() + data.len() / self.stride * self.unit > LIMIT / 8 {
            return None;
        }
        if self.split {
            let (mut left, mut right) = (Pcm::default(), Pcm::default());
            let (a, b) = data.split_at(data.len() / 2);
            let one = Self {
                split: false,
                ..self.clone()
            };
            one.decode(a, &mut left)?;
            one.decode(b, &mut right)?;
            out.extend(left.iter().zip(right.iter()).map(|(l, r)| [l[0], r[0]]));
            return Some(());
        }
        if self.unit > 1 {
            for block in data.chunks(self.stride) {
                self.block(block, out);
            }
            return Some(());
        }
        fn run<const N: usize>(
            f: &Format,
            data: &[u8],
            out: &mut Pcm,
            sample: impl Fn([u8; N]) -> f32,
        ) {
            let load = |b: &[u8]| {
                let mut v: [u8; N] = b.try_into().unwrap();
                if f.big {
                    v.reverse()
                }
                sample(v)
            };
            match f.channels {
                1 => out.extend(data.as_chunks::<N>().0.iter().map(|b| [load(b); 2])),
                2 => out.extend(
                    data.chunks_exact(2 * N)
                        .map(|b| [load(&b[..N]), load(&b[N..])]),
                ),
                n => out.add(
                    mix::wide(&f.weights),
                    data.chunks_exact(n * N).map(|b| {
                        let mut sum = mix::Gains::default();
                        for (b, w) in b.as_chunks::<N>().0.iter().zip(&f.weights) {
                            let v = load(b);
                            for (sum, w) in sum.iter_mut().zip(w) {
                                *sum += v * w
                            }
                        }
                        sum
                    }),
                ),
            }
        }
        let clean = |v: f32| if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
        match (self.tag, self.size) {
            (3, 4) => run(self, data, out, |b| clean(f32::from_le_bytes(b))),
            (3, 8) => run(self, data, out, |b| clean(f64::from_le_bytes(b) as f32)),
            (6, _) => run(self, data, out, |[b]| alaw(b)),
            (7, _) => run(self, data, out, |[b]| ulaw(b)),
            (_, 1) if self.big => run(self, data, out, |[b]| b as i8 as f32 / 128.),
            (_, 1) => run(self, data, out, |[b]| (b as f32 - 128.) / 128.),
            (_, 2) => run(self, data, out, |b| i16::from_le_bytes(b) as f32 / 32768.),
            (_, 3) => run(self, data, out, |[a, b, c]| {
                i32::from_le_bytes([0, a, b, c]) as f32 / 2147483648.
            }),
            (AES, _) => run(self, data, out, |b| {
                (i32::from_le_bytes(b) << 4 & !255) as f32 / 2147483648.
            }),
            (_, 4) => run(self, data, out, |b| {
                i32::from_le_bytes(b) as f32 / 2147483648.
            }),
            (_, 8) => run(self, data, out, |b| {
                i64::from_le_bytes(b) as f32 / 9223372036854775808.
            }),
            _ => return None,
        }
        Some(())
    }
    // A short final block yields fewer frames. A block which does not hold
    // its own header is silent.
    fn block(&self, b: &[u8], out: &mut Pcm) {
        let c = self.channels;
        let mut all = vec![];
        let mut put = |i: usize, ch: usize, v: i32| {
            if all.len() <= i {
                all.resize(i + 1, mix::Gains::default())
            }
            for (o, w) in all[i].iter_mut().zip(self.weights[ch]) {
                *o += v as f32 / 32768. * w
            }
        };
        match self.tag {
            MS => {
                if b.len() < 7 * c {
                    return;
                }
                let word = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i32;
                let mut state: Vec<_> = (0..c)
                    .map(|ch| {
                        let k = COEFFICIENTS[(b[ch] as usize).min(6)];
                        let at = |i: usize| word(c + 2 * (i * c + ch));
                        (k, at(0), at(1), at(2))
                    })
                    .collect();
                for (ch, s) in state.iter().enumerate() {
                    put(0, ch, s.3);
                    put(1, ch, s.2);
                }
                let nibbles = b[7 * c..].iter().flat_map(|v| [v >> 4, v & 15]);
                for (n, code) in nibbles.enumerate() {
                    let (k, delta, a, z) = &mut state[n % c];
                    let signed = ((code ^ 8) as i32) - 8;
                    let v = ((*a * k[0] + *z * k[1]) / 256 + signed * *delta).clamp(-32768, 32767);
                    (*z, *a) = (*a, v);
                    *delta = (*delta * ADAPT[code as usize] / 256).max(16);
                    put(2 + n / c, n % c, v);
                }
            }
            QT => {
                for (ch, b) in b.as_chunks::<34>().0.iter().enumerate() {
                    let head = i16::from_be_bytes([b[0], b[1]]) as i32;
                    let mut s = (head & !127, (head & 127).min(88));
                    for (i, v) in b[2..].iter().flat_map(|v| [v & 15, v >> 4]).enumerate() {
                        put(i, ch, ima(&mut s, v));
                    }
                }
            }
            _ => {
                if b.len() < 4 * c {
                    return;
                }
                for (ch, h) in b.as_chunks::<4>().0.iter().take(c).enumerate() {
                    let first = i16::from_le_bytes([h[0], h[1]]) as i32;
                    let mut s = (first, (h[2] as i32).min(88));
                    put(0, ch, first);
                    let mut i = 1;
                    for group in b[4 * c..].chunks_exact(4 * c) {
                        for v in group[4 * ch..4 * ch + 4]
                            .iter()
                            .flat_map(|v| [v & 15, v >> 4])
                        {
                            put(i, ch, ima(&mut s, v));
                            i += 1
                        }
                    }
                }
            }
        }
        out.add(mix::wide(&self.weights), all)
    }
}
const COEFFICIENTS: [[i32; 2]; 7] = [
    [256, 0],
    [512, -256],
    [0, 0],
    [192, 64],
    [240, 0],
    [460, -208],
    [392, -232],
];
const ADAPT: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
fn ima(s: &mut (i32, i32), code: u8) -> i32 {
    let step = STEPS[s.1 as usize];
    let mut d = step >> 3;
    for (bit, shift) in [(4, 0), (2, 1), (1, 2)] {
        if code & bit != 0 {
            d += step >> shift
        }
    }
    s.0 = (s.0 + if code & 8 != 0 { -d } else { d }).clamp(-32768, 32767);
    s.1 = (s.1 + [-1, -1, -1, -1, 2, 4, 6, 8][(code & 7) as usize]).clamp(0, 88);
    s.0
}
// ITU-T G.711 companding.
fn ulaw(b: u8) -> f32 {
    let a = b as i32 ^ 255;
    let v = ((((a & 15) * 8) + 132) << ((a >> 4) & 7)) - 132;
    (if a & 128 != 0 { -v } else { v }) as f32 / 32768.
}
fn alaw(b: u8) -> f32 {
    let a = b as i32 ^ 85;
    let q = (a & 15) * 16;
    let v = match (a >> 4) & 7 {
        0 => q + 8,
        e => (q + 264) << (e - 1),
    };
    (if a & 128 != 0 { v } else { -v }) as f32 / 32768.
}

pub(super) enum Codec {
    Samples(Format),
    /// A WAVEFORMATEX structure naming a compressed payload.
    Wave(Vec<u8>),
}
/// Where the sound of a file lies.
pub(super) struct Source {
    pub codec: Codec,
    pub pos: u64,
    pub len: u64,
    /// Sample frames, for formats whose last block is padded.
    pub count: Option<u64>,
}
fn read<R: Read + Seek>(r: &mut R, pos: u64, n: usize) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0; n];
    r.read_exact(&mut b).ok()?;
    Some(b)
}
const W64: [u8; 12] = [
    0xf3, 0xac, 0xd3, 0x11, 0x8c, 0xd1, 0, 0xc0, 0x4f, 0x8e, 0xdb, 0x8a,
];
/// Compressed surround sound stored as if it were samples, meant for a
/// digital output. As samples it is loud noise.
pub(super) fn disguised(b: &[u8]) -> Option<&'static str> {
    let find = |key: &[u8]| b.windows(key.len()).position(|w| w == key);
    let repeated = |key: &[u8]| {
        let i = find(key)? + key.len();
        b[i..].windows(key.len()).any(|w| w == key).then_some(i)
    };
    // IEC 61937 bursts begin with two sync words and the kind of data.
    if let Some(i) = repeated(b"\x72\xf8\x1f\x4e") {
        return Some(match b.get(i)? & 31 {
            1 | 21 => "Dolby Digital",
            11..=13 | 17 => "DTS",
            22 => "Dolby TrueHD",
            _ => "Compressed sound",
        });
    }
    // Two frames of DTS whose sync words are not just loud samples.
    let mut at = 0;
    for _ in 0..2 {
        let next = (at..b.len()).find_map(|i| Some(i + crate::dts::header(&b[i..])?.size))?;
        at = next
    }
    Some("DTS")
}
/// Sound for a digital output, or DTS that says so.
pub(super) struct Hidden {
    pub codec: crate::demux::Codec,
    pub pos: u64,
    pub len: u64,
    /// Bytes per second if they are samples in disguise.
    pub pace: Option<f64>,
}
impl Hidden {
    pub fn open<R: Read + Seek>(r: &mut R) -> Option<Self> {
        use crate::demux::Codec as Kind;
        let s = Source::find(r)?;
        let (codec, pace) = match &s.codec {
            Codec::Wave(f) if short(f, 0)? == 0x2001 => (Kind::Dts, None),
            Codec::Wave(_) => return None,
            Codec::Samples(f) => {
                let codec = match disguised(&read(r, s.pos, s.len.min(1 << 16) as usize)?)? {
                    "DTS" => Kind::Dts,
                    "Dolby Digital" => Kind::Dolby,
                    _ => return None,
                };
                (codec, Some((f.rate * f.stride) as f64 / f.unit as f64))
            }
        };
        Some(Self {
            codec,
            pos: s.pos,
            len: s.len,
            pace,
        })
    }
}
impl Source {
    pub fn open<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let s = Self::find(r)?;
        if disguised(&read(r, s.pos, s.len.min(1 << 16) as usize)?).is_some() {
            return None;
        }
        (s.len > 0).then_some(s)
    }
    /// Lengths beyond the end of the file belong to interrupted recordings
    /// and downloads. Play what is there.
    fn find<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let end = r.seek(SeekFrom::End(0)).ok()?;
        let h = read(r, 0, 12)?;
        let mut s = match &h[..4] {
            b"RIFF" | b"RF64" | b"BW64" if &h[8..] == b"WAVE" => Self::riff(r, end)?,
            b"riff" if h[4..] == *b"\x2e\x91\xcf\x11\xa5\xd6\x28\xdb" => Self::wave64(r, end)?,
            b"FORM" if matches!(&h[8..], b"AIFF" | b"AIFC") => Self::aiff(r, end)?,
            b".snd" => Self::sun(r)?,
            _ => return None,
        };
        s.len = s.len.min(end.checked_sub(s.pos)?);
        if let Codec::Wave(f) = &s.codec
            && matches!(short(f, 0)?, 10 | 0x160..=0x163)
        {
            // Windows Media packets are fixed in size.
            s.len -= s.len % short(f, 12)?.max(1) as u64;
        }
        if let Codec::Samples(f) = &s.codec {
            let stride = f.stride as u64;
            if f.unit == 1 {
                s.len -= s.len % stride;
                s.count = Some(s.len / stride);
            } else {
                let all = s.len.div_ceil(stride) * f.unit as u64;
                s.count = Some(s.count.filter(|n| *n > 0).unwrap_or(all).min(all));
            }
        }
        Some(s)
    }
    fn riff<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut fmt, mut data, mut long, mut fact) = (12, None, None, None, None);
        while let Some(h) = read(r, p, 8) {
            crate::index::active()?;
            let mut n = le(&h, 4)? as u64;
            p += 8;
            match &h[..4] {
                b"ds64" if n >= 24 => {
                    long = Some(u64::from_le_bytes(read(r, p + 8, 8)?.try_into().ok()?))
                }
                b"fmt " if n <= 4096 => fmt = Some(read(r, p, n as usize)?),
                b"fact" if n >= 4 => fact = le(&read(r, p, 4)?, 0).map(|v| v as u64),
                b"data" => {
                    if n == 0xffffffff {
                        n = long.unwrap_or(end - p.min(end))
                    } else if n == 0 {
                        // The writer could not go back to fill in the length.
                        n = end - p.min(end)
                    }
                    data = Some((p, n));
                    if fmt.is_some() {
                        break;
                    }
                }
                _ => (),
            }
            p = p.checked_add(n + n % 2)?;
        }
        Self::wave(&fmt?, data?, fact)
    }
    fn wave(fmt: &[u8], (pos, len): (u64, u64), fact: Option<u64>) -> Option<Self> {
        let codec = match wave_format(fmt) {
            Some(f) if !matches!(short(&f, 0)?, 1..=3 | 6 | 7 | IMA) => Codec::Wave(f.into_owned()),
            _ => Codec::Samples(Format::wave(fmt)?),
        };
        Some(Self {
            codec,
            pos,
            len,
            count: fact,
        })
    }
    fn wave64<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut fmt, mut fact) = (40, None, None);
        while let Some(h) = read(r, p, 24) {
            crate::index::active()?;
            let n = u64::from_le_bytes(h[16..].try_into().ok()?);
            if h[4..16] != W64 || n < 24 {
                return None;
            }
            match &h[..4] {
                b"fmt " if n <= 4096 => fmt = Some(read(r, p + 24, n as usize - 24)?),
                b"fact" if n >= 32 => fact = le(&read(r, p + 24, 4)?, 0).map(|v| v as u64),
                b"data" => return Self::wave(&fmt?, (p + 24, (n - 24).min(end)), fact),
                _ => (),
            }
            p = p.checked_add(n.checked_next_multiple_of(8)?)?;
        }
        None
    }
    fn aiff<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut common, mut data) = (12, None, None);
        while let Some(h) = read(r, p, 8) {
            crate::index::active()?;
            let mut n = be(&h, 4)? as u64;
            p += 8;
            match &h[..4] {
                b"COMM" if (18..=4096).contains(&n) => common = Some(read(r, p, n as usize)?),
                b"SSND" => {
                    if n < 8 {
                        n = end - p.min(end)
                    }
                    let skip = 8 + be(&read(r, p, 4)?, 0)? as u64;
                    data = Some((p + skip, n.checked_sub(skip)?));
                }
                _ => (),
            }
            p = p.checked_add(n + n % 2)?;
        }
        let (d, (pos, len)) = (common?, data?);
        let format = Self::aiff_format(&d)?;
        Some(Self {
            codec: Codec::Samples(format),
            pos,
            len,
            count: None,
        })
    }
    fn aiff_format(d: &[u8]) -> Option<Format> {
        let channels = be(d, 0)? >> 16;
        let bits = (be(d, 6)? >> 16).next_multiple_of(8);
        // The rate is an 80-bit extended precision number.
        let exponent = (be(d, 8)? >> 16) as i32 - 16383 - 31;
        let rate = (be(d, 10)? as f64 * 2f64.powi(exponent)).round() as usize;
        let speakers = match channels {
            0 | 65.. => return None,
            n => mix::mask_order(0, n),
        };
        let (tag, bits, big) = Self::aiff_codec(d.get(18..22).unwrap_or(b"NONE"), bits)?;
        if tag == QT {
            Format::adpcm(rate, QT, 34 * channels, &speakers)
        } else {
            // Signed bytes, unlike WAVE.
            Format::new(rate, bits, tag, big || bits == 8 && tag == 1, &speakers)
        }
    }
    fn aiff_codec(code: &[u8], bits: usize) -> Option<(usize, usize, bool)> {
        Some(match code {
            b"NONE" | b"twos" => (1, bits, true),
            b"sowt" => (1, bits, false),
            b"raw " => (1, 8, false),
            b"in24" => (1, 24, true),
            b"in32" => (1, 32, true),
            b"42ni" => (1, 24, false),
            b"23ni" => (1, 32, false),
            b"fl32" | b"FL32" => (3, 32, true),
            b"fl64" | b"FL64" => (3, 64, true),
            b"ulaw" | b"ULAW" => (7, 8, true),
            b"alaw" | b"ALAW" => (6, 8, true),
            b"ima4" => (QT, 16, true),
            _ => return None,
        })
    }
    fn sun<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let h = read(r, 0, 24)?;
        let (tag, bits) = match be(&h, 12)? {
            1 => (7, 8),
            n @ 2..=5 => (1, (n - 1) * 8),
            6 => (3, 32),
            7 => (3, 64),
            27 => (6, 8),
            _ => return None,
        };
        let channels = be(&h, 20)?;
        if !(1..=64).contains(&channels) {
            return None;
        }
        Some(Self {
            codec: Codec::Samples(Format::new(
                be(&h, 16)?,
                bits,
                tag,
                true,
                &mix::mask_order(0, channels),
            )?),
            pos: be(&h, 4)?.max(24) as u64,
            len: match be(&h, 8)? {
                0 | 0xffffffff => u64::MAX,
                n => n as u64,
            },
            count: None,
        })
    }
}
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let s = Source::open(&mut std::io::Cursor::new(b))?;
    let data = b.get(s.pos as usize..(s.pos + s.len) as usize)?;
    match &s.codec {
        Codec::Wave(fmt) => m.wave(fmt, data),
        Codec::Samples(f) => {
            m.rate = f.rate as u32;
            f.decode(data, &mut m.samples)?;
            m.samples.truncate(s.count? as usize);
            Some(())
        }
    }
}
#[test]
fn surround_in_samples() {
    let mut b = vec![0; 64];
    assert_eq!(disguised(&b), None);
    b.extend(b"\x72\xf8\x1f\x4e\x01\x00\x00\x38");
    assert_eq!(disguised(&b), None);
    b.extend_from_within(..);
    assert_eq!(disguised(&b), Some("Dolby Digital"));
}
#[test]
fn adpcm_blocks() {
    // A steady state decodes to the header value plus known steps.
    let f = Format::adpcm(8000, IMA, 8, &[mix::FC]).unwrap();
    assert_eq!(f.unit, 9);
    let mut out = Pcm::default();
    f.decode(&[0, 1, 0, 0, 0, 0, 0, 0], &mut out).unwrap();
    assert_eq!(out, [[256. / 32768.; 2]; 9]);
    out.clear();
    f.decode(&[0, 1, 0, 0, 7], &mut out).unwrap();
    assert_eq!(out.len(), 1);
    let f = Format::adpcm(8000, MS, 9, &[mix::FC]).unwrap();
    out.clear();
    f.decode(&[0, 16, 0, 0, 2, 0, 1, 0x10, 0x00], &mut out)
        .unwrap();
    assert_eq!(
        out.iter().map(|v| v[0] * 32768.).collect::<Vec<_>>(),
        [256., 512., 528., 528., 528., 528.]
    );
}
#[test]
fn aiff_chunk_order() {
    let mut b = b"FORM\0\0\0\0AIFCSSND\0\0\0\x0c\0\0\0\0\0\0\0\0\x00\x40\x00\xc0".to_vec();
    assert!(Source::open(&mut std::io::Cursor::new(&b)).is_none());
    b.extend(b"COMM\0\0\0\x16\0\x02\0\0\0\x01\0\x10\x40\x0e\xac\x44\0\0\0\0\0\0sowt");
    let m = Media::decode(&b).unwrap();
    assert_eq!((m.rate, &m.samples[..]), (44100, &[[0.5, -0.5]][..]));
}

#[test]
fn aiff_skips_odd_chunk_padding_and_checks_sound_offset() {
    use std::io::Cursor;
    let mut b = b"FORM\0\0\0\0AIFFJUNK\0\0\0\x01X\0".to_vec();
    b.extend(b"COMM\0\0\0\x12\0\x02\0\0\0\x01\0\x10\x40\x0e\xac\x44\0\0\0\0\0\0");
    b.extend(b"SSND\0\0\0\x0e\0\0\0\x02\0\0\0\0AB\x40\0\xc0\0");
    let source = Source::open(&mut Cursor::new(&b)).unwrap();
    assert_eq!((source.pos, source.len), (b.len() as u64 - 4, 4));
    let offset = b.len() - 11;
    b[offset] = 7;
    assert!(Source::open(&mut Cursor::new(&b)).is_none());
}
