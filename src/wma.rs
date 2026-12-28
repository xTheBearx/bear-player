// Fixed-size WMA Standard blocks. The run/level prefix maps (books 89
// and 90) were measured with synthetic single-coefficient test packets.
// Values 0 and 1 terminate and escape, respectively. The remaining
// entries pack (run << 8 | magnitude) + 1. Book 17 is the AAC scale VLC.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

pub(crate) struct Track {
    rate: usize,
    channels: usize,
    stride: usize,
    frames: usize,
    // First coded frame and bit offset of each superframe.
    starts: Vec<(usize, usize)>,
    header_bits: usize,
    n: usize,
    v1: bool,
    bands: Vec<usize>,
    window: Vec<f64>,
}
impl Track {
    pub(crate) fn new(
        fmt: &[u8],
        bytes: u64,
        r: &mut (impl Read + Seek),
        base: u64,
    ) -> Option<Self> {
        let v1 = short(fmt, 0)? == 0x160;
        let channels = short(fmt, 2)?;
        let rate = le(fmt, 4)?;
        let stride = short(fmt, 12)?;
        let extra = short(fmt, 16)?;
        let flags = short(fmt.get(18..18 + extra)?, if v1 { 2 } else { 4 })?;
        if !matches!(flags, 1 | 3)
            || !(1..=2).contains(&channels)
            || stride == 0
            || !bytes.is_multiple_of(stride as u64)
        {
            return None;
        }
        let n = match rate {
            8000 => 512,
            22050 => 1024,
            44100 => 2048,
            32000 | 48000 if !v1 => 2048,
            _ => return None,
        };
        // Below these rates the encoder can use different entropy tables
        // or noise substitution. Do not misinterpret those bits as levels.
        let bitrate = le(fmt, 8)? as u64 * 8;
        if bitrate < (rate as u64 * 2).max(32000) {
            return None;
        }
        let packets = usize::try_from(bytes / stride as u64).ok()?;
        if packets < 2 || packets.checked_mul(n).is_none() {
            return None;
        }
        let mut starts = Vec::new();
        let mut header_bits = 0;
        let mut frames = packets;
        if flags == 3 {
            // The continuation length is in bits. Its width depends on the
            // nominal frame size, independently of the ASF packet layout.
            let units = 8 * (rate * channels) as u64;
            let average = (bitrate * n as u64 + units / 2) / units;
            let width = average.ilog2() as usize + 5;
            header_bits = 8 + width;
            if width > 32 || stride * 8 <= header_bits || packets > 4_000_000 {
                return None;
            }
            let mut buf = [0; 5];
            frames = 0;
            for i in 0..packets {
                crate::index::active()?;
                r.seek(SeekFrom::Start(base.checked_add((i * stride) as u64)?))
                    .ok()?;
                r.read_exact(&mut buf[..header_bits.div_ceil(8)]).ok()?;
                let mut b = Bits::new(&buf);
                b.skip(4)?;
                let count = b.get(4)?;
                let start = header_bits + b.get(width)?;
                if count == 0 || (i == 0 && count == 1) || start > stride * 8 {
                    return None;
                }
                starts.push((frames, start));
                // The last frame starting in each packet is completed in
                // the next packet. The final unfinished tail is discarded.
                frames += count;
            }
            frames -= 1;
            if frames < 2 || frames.checked_mul(n).is_none() {
                return None;
            }
        }
        let mut bands = vec![];
        for hz in [
            100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
            3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500, 24500,
        ] {
            let step = if v1 { 1 } else { 4 };
            let edge = ((2 * n * hz + rate * step / 2) / (rate * step) * step).min(n);
            if edge > bands.last().copied().unwrap_or(0) {
                bands.push(edge)
            }
            if edge == n {
                break;
            }
        }
        Some(Self {
            n,
            channels,
            rate,
            stride,
            frames,
            starts,
            header_bits,
            v1,
            bands,
            window: aac::window(n, false),
        })
    }
    pub(crate) fn count(&self) -> usize {
        (self.frames - 1) * self.n
    }
    fn block(&self, b: &mut Bits) -> Option<Vec<[f64; 2]>> {
        let stereo = self.channels == 2;
        let ms = stereo && b.flag()?;
        let used = [b.flag()?, stereo && b.flag()?];
        let n = self.n;
        let mut out = vec![[0.; 2]; n * 2];
        if !used.contains(&true) {
            return Some(out);
        }
        let mut gain = 1;
        loop {
            let part = b.get(7)?;
            gain += part;
            if gain > 255 {
                return None;
            }
            if part != 127 {
                break;
            }
        }
        let width = match gain {
            1..=14 => 13,
            15..=31 => 12,
            32..=39 => 11,
            40..=44 => 10,
            _ => 9,
        };
        let level = 10f64.powf(gain as f64 / 20.) / 32768.
            * if self.v1 { (n as f64 / 2.).sqrt() } else { 1. };
        let mut scales = [vec![], vec![]];
        for c in 0..self.channels {
            if !used[c] {
                continue;
            }
            let mut exp = 36i32;
            for &end in &self.bands {
                if self.v1 && scales[c].is_empty() {
                    exp = b.get(5)? as i32 + 10
                } else {
                    exp += b.code(17)? as i32 - 60;
                }
                if !(-60..=95).contains(&exp) {
                    return None;
                }
                scales[c].resize(end, exp);
            }
        }
        for c in 0..self.channels {
            if used[c] {
                let peak = *scales[c].iter().max()?;
                let mut spectrum = vec![0.; n];
                let mut k = if self.v1 { 3 } else { 0 };
                let stop = n - n * 9 / 100;
                while k < stop {
                    let (run, mag) = match b.code(89 + usize::from(ms && c == 1))? {
                        0 => break,
                        1 => {
                            let mag = b.get(width)?;
                            (b.get(n.ilog2() as usize)?, mag)
                        }
                        symbol => ((symbol - 1) >> 8, (symbol - 1) & 255),
                    };
                    k += run;
                    if k >= stop {
                        return None;
                    }
                    let sign = if b.flag()? { -1. } else { 1. };
                    spectrum[k] =
                        sign * mag as f64 * level * 10f64.powf((scales[c][k] - peak) as f64 / 16.);
                    k += 1;
                }
                for (j, x) in aac::inverse(&spectrum).into_iter().enumerate() {
                    out[j][c] = x * 2. * self.window[j.min(2 * n - 1 - j)];
                }
            }
            // In v1 stereo, each channel ends at the next byte boundary
            // in the original packet, including its superframe header.
            if self.v1 && stereo {
                b.skip((8 - b.pos % 8) % 8)?
            }
        }
        for x in &mut out {
            if ms {
                *x = [x[0] + x[1], x[0] - x[1]]
            } else if !stereo {
                x[1] = x[0]
            }
        }
        Some(out)
    }
    pub(crate) fn load(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        sample: usize,
    ) -> Option<()> {
        self.range(r, base, m, sample / self.n, 16)
    }
    fn range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        first: usize,
        blocks: usize,
    ) -> Option<()> {
        if first >= self.frames - 1 {
            return None;
        }
        m.rate = self.rate as u32;
        m.origin = first * self.n;
        m.samples.clear();
        // Two startup blocks are discarded. Each retained block overlaps
        // exactly one predecessor. At EOF only its windowed tail remains.
        let mut packet = self
            .starts
            .partition_point(|&(f, _)| f <= first + 1)
            .saturating_sub(1);
        let mut frame = if self.starts.is_empty() {
            first + 1
        } else {
            self.starts[packet].0
        };
        let end = (first + 1 + blocks).min(self.frames);
        let mut previous: Vec<[f64; 2]> = Vec::new();
        let mut bytes = vec![0; self.stride];
        let mut continuation = vec![0; self.stride];
        let offset = if self.starts.is_empty() {
            frame
        } else {
            packet
        };
        r.seek(SeekFrom::Start(
            base.checked_add((offset * self.stride) as u64)?,
        ))
        .ok()?;
        while frame <= end {
            crate::index::active()?;
            let mut start = 0;
            let mut limit = self.stride * 8;
            let mut next = frame + 1;
            if frame < self.frames {
                bytes.truncate(self.stride);
                r.read_exact(&mut bytes).ok()?;
                if !self.starts.is_empty() {
                    start = self.starts.get(packet)?.1;
                    next = self.frames;
                    if let Some(&(f, to)) = self.starts.get(packet + 1) {
                        next = f;
                        let len = to.div_ceil(8);
                        r.read_exact(&mut continuation[..len]).ok()?;
                        r.seek(SeekFrom::Current(-(len as i64))).ok()?;
                        let mut extra = Bits::new(&continuation[..len]);
                        extra.skip(self.header_bits)?;
                        limit += to - self.header_bits;
                        while extra.pos < to {
                            let take = 8.min(to - extra.pos);
                            bytes.push((extra.get(take)? << (8 - take)) as u8);
                        }
                    }
                    packet += 1;
                }
            }
            let mut bits = Bits {
                data: &bytes,
                pos: start,
                end: limit,
            };
            while frame < next && frame <= end {
                let current = if frame == self.frames {
                    vec![[0.; 2]; self.n]
                } else {
                    self.block(&mut bits)?
                };
                frame += 1;
                if frame <= first + 1 {
                    continue;
                }
                if !previous.is_empty() {
                    for j in 0..self.n {
                        m.samples.push(std::array::from_fn(|c| {
                            (previous[self.n + j][c] + current[j][c]) as f32
                        }));
                    }
                }
                previous = current;
            }
        }
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let track = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if track.count() > LIMIT / 8 {
        return None;
    }
    track.range(&mut Cursor::new(audio), 0, m, 0, track.frames)
}

#[test]
fn reject_incompatible_headers() {
    let mut fmt = [0u8; 28];
    fmt[..4].copy_from_slice(&[0x61, 1, 2, 0]);
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&743u16.to_le_bytes());
    fmt[16] = 10;
    fmt[22] = 1;
    let t = Track::new(&fmt, 743 * 8, &mut Cursor::new([]), 0).unwrap();
    assert_eq!(t.count(), 7 * 2048);
    assert!(t.block(&mut Bits::new(&[255])).is_none());
    assert!(Track::new(&fmt, 743 * 8 - 1, &mut Cursor::new([]), 0).is_none());
    for flags in [0, 2, 3, 5, 7] {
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
    assert!(parse(&data[..18]).is_none());
    data[17] = 255;
    assert!(parse(&data).is_none());
    data[17] = 0;
    data[16] = 0;
    assert!(parse(&data).is_none());
}
