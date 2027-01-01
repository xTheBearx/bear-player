// Uncompressed and ADPCM sound: WAVE, RF64, Wave64, AIFF, AIFF-C and Sun
// audio. Parsing works on any reader so that whole files and streams agree.
use crate::{
    Media, binary::LIMIT, binary::be, binary::le, binary::short, binary::wave_format, mix,
    mix::Speaker, surround::Pcm,
};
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
/// Container-defined sample representation before channel selection.
#[derive(Clone, Copy)]
pub(super) struct Encoding {
    bits: usize,
    tag: usize,
    big: bool,
}

impl Encoding {
    pub fn new(bits: usize, tag: usize, big: bool) -> Self {
        Self { bits, tag, big }
    }
    pub fn format(self, rate: usize, speakers: &[Speaker]) -> Option<Format> {
        let Self { bits, tag, big } = self;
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
        Some(Format {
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
    pub fn pair(self, rate: usize, channels: usize, first: usize) -> Option<Format> {
        let mut f = self.format(rate, &mix::mask_order(0, channels))?;
        f.weights = vec![mix::Gains::default(); channels];
        f.weights.get_mut(first)?[0] = 1.;
        match f.weights.get_mut(first + 1) {
            Some(w) => w[1] = 1.,
            None => f.weights[first][1] = 1.,
        }
        Some(f)
    }
}

impl Format {
    /// Two of the eight channels in the words of AES3, SMPTE ST 331.
    pub fn digital(rate: usize, first: usize) -> Option<Self> {
        let mut f = Encoding::new(32, 1, false).pair(rate, 8, first)?;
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
        if c == 0 {
            return None;
        }
        let unit = match tag {
            MS => stride.checked_sub(7 * c)? * 2 / c + 2,
            QT => 64,
            _ => stride.checked_sub(4 * c)? / (4 * c) * 8 + 1,
        };
        if !(1..=2).contains(&c) && tag == MS || c > 8 || stride > 65536 {
            return None;
        }
        let mut f = Encoding::new(16, 1, false).format(rate, speakers)?;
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
        Encoding::new(bits, tag, false).format(rate, &speakers)
    }
    /// Append every complete frame or block of `data`.
    pub fn decode(&self, data: &[u8], out: &mut Pcm) -> Option<()> {
        if out.len() + data.len() / self.stride * self.unit > LIMIT / 8 {
            return None;
        }
        if self.split {
            return self.split_samples(data, out);
        }
        if self.unit > 1 {
            for block in data.chunks(self.stride) {
                self.block(block, out);
            }
            return Some(());
        }
        self.interleaved(data, out)
    }

    fn split_samples(&self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let (mut left, mut right) = (Pcm::default(), Pcm::default());
        let (a, b) = data.split_at(data.len() / 2);
        let one = Self {
            split: false,
            ..self.clone()
        };
        one.decode(a, &mut left)?;
        one.decode(b, &mut right)?;
        out.extend(left.iter().zip(right.iter()).map(|(l, r)| [l[0], r[0]]));
        Some(())
    }

    fn mix_frame<const N: usize>(&self, b: &[u8], load: &impl Fn(&[u8]) -> f32) -> mix::Gains {
        let mut sum = mix::Gains::default();
        for (b, w) in b.as_chunks::<N>().0.iter().zip(&self.weights) {
            let v = load(b);
            for (sum, w) in sum.iter_mut().zip(w) {
                *sum += v * w
            }
        }
        sum
    }

    fn run<const N: usize>(&self, data: &[u8], out: &mut Pcm, sample: impl Fn([u8; N]) -> f32) {
        let load = |b: &[u8]| {
            let mut v: [u8; N] = b.try_into().unwrap();
            if self.big {
                v.reverse()
            }
            sample(v)
        };
        match self.channels {
            1 => out.extend(data.as_chunks::<N>().0.iter().map(|b| [load(b); 2])),
            2 => out.extend(
                data.chunks_exact(2 * N)
                    .map(|b| [load(&b[..N]), load(&b[N..])]),
            ),
            n => out.add(
                mix::wide(&self.weights),
                data.chunks_exact(n * N)
                    .map(|b| self.mix_frame::<N>(b, &load)),
            ),
        }
    }

    fn interleaved(&self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let clean = |v: f32| if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
        match (self.tag, self.size) {
            (3, 4) => self.run(data, out, |b| clean(f32::from_le_bytes(b))),
            (3, 8) => self.run(data, out, |b| clean(f64::from_le_bytes(b) as f32)),
            (6, _) => self.run(data, out, |[b]| alaw(b)),
            (7, _) => self.run(data, out, |[b]| ulaw(b)),
            (AES, _) => self.run(data, out, |b| {
                (i32::from_le_bytes(b) << 4 & !255) as f32 / 2147483648.
            }),
            _ => return self.integer(data, out),
        }
        Some(())
    }

    fn integer(&self, data: &[u8], out: &mut Pcm) -> Option<()> {
        match self.size {
            1 if self.big => self.run(data, out, |[b]| b as i8 as f32 / 128.),
            1 => self.run(data, out, |[b]| (b as f32 - 128.) / 128.),
            2 => self.run(data, out, |b| i16::from_le_bytes(b) as f32 / 32768.),
            3 => self.run(data, out, |[a, b, c]| {
                i32::from_le_bytes([0, a, b, c]) as f32 / 2147483648.
            }),
            4 => self.run(data, out, |b| i32::from_le_bytes(b) as f32 / 2147483648.),
            8 => self.run(data, out, |b| {
                i64::from_le_bytes(b) as f32 / 9223372036854775808.
            }),
            _ => return None,
        }
        Some(())
    }
}
mod adpcm;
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
mod container;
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
