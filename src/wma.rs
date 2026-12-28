// WMA Standard blocks. The run/level prefix maps (books 89
// and 90) were measured with synthetic single-coefficient test packets.
// Values 0 and 1 terminate and escape, respectively. The remaining
// entries pack (run << 8 | magnitude) + 1. Book 17 is the AAC scale VLC.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

#[derive(Default, Clone)]
struct History {
    sizes: Option<(usize, usize)>,
    scales: [Vec<i32>; 2],
}
// Short-block exponent band ends, measured with stepped exponents
// and a uniform spectrum. Full-size bands use the frequency grid below.
fn short_bands(rate: usize, n: usize) -> Option<&'static [usize]> {
    Some(match (rate, n) {
        (44100 | 48000, 128) => &[4, 8, 12, 16, 20, 28, 36, 44, 56, 72, 92, 128],
        (32000, 128) => &[4, 8, 16, 20, 24, 36, 52, 76, 96, 124, 128],
        (22050, 128) => &[4, 12, 16, 24, 32, 44, 64, 88, 112, 128],
        (8000, 128) => &[
            4, 8, 12, 16, 20, 24, 28, 36, 40, 48, 56, 64, 76, 88, 100, 116, 128,
        ],
        (44100, 1024) => &[
            4, 8, 12, 20, 24, 28, 36, 44, 52, 60, 68, 80, 92, 108, 124, 148, 172, 204, 248, 296,
            356, 440, 556, 720, 1024,
        ],
        (44100 | 48000, 512) => &[
            4, 12, 20, 24, 36, 48, 56, 64, 88, 104, 124, 148, 180, 220, 280, 360, 512,
        ],
        (44100 | 48000, 256) => &[
            4, 12, 16, 24, 32, 36, 44, 52, 64, 76, 88, 112, 140, 180, 256,
        ],
        (48000, 1024) => &[
            4, 8, 12, 16, 20, 28, 32, 40, 48, 56, 64, 72, 84, 100, 116, 136, 156, 188, 228, 272,
            328, 404, 512, 660, 1024,
        ],
        (32000, 1024) => &[
            8, 12, 20, 24, 32, 40, 48, 60, 68, 80, 96, 112, 128, 148, 172, 200, 236, 280, 340, 408,
            492, 608, 768, 992, 1024,
        ],
        (32000, 512) => &[
            8, 12, 20, 28, 40, 56, 76, 100, 140, 172, 204, 248, 304, 384, 496, 512,
        ],
        (32000, 256) => &[
            4, 12, 16, 20, 28, 36, 52, 72, 84, 104, 124, 152, 192, 248, 256,
        ],
        (22050, 512) => &[
            4, 8, 12, 20, 24, 28, 36, 44, 52, 60, 68, 80, 92, 108, 124, 148, 172, 204, 248, 296,
            356, 440, 512,
        ],
        (22050, 256) => &[4, 12, 20, 24, 36, 48, 64, 88, 104, 124, 148, 180, 220, 256],
        (8000, 256) => &[
            8, 12, 20, 24, 32, 40, 48, 60, 68, 80, 96, 112, 128, 148, 172, 200, 236, 256,
        ],

        _ => return None,
    })
}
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
    windows: Vec<Vec<f64>>,
    size_bits: usize,
    checkpoints: std::collections::BTreeMap<usize, History>,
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
        if !(matches!(flags, 1 | 3) || (!v1 && matches!(flags, 5 | 7 | 21 | 23 | 29 | 31)))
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
        if flags & 2 != 0 {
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
        let max_shift = if flags & 4 == 0 {
            0
        } else {
            ((flags >> 3)
                + if bitrate / channels as u64 >= 32000 {
                    3
                } else {
                    1
                })
            .min(n.ilog2() as usize - 7)
        };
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
            windows: (0..=max_shift)
                .map(|s| aac::window(n >> s, false))
                .collect(),
            size_bits: if max_shift == 0 {
                0
            } else {
                max_shift.ilog2() as usize + 1
            },
            checkpoints: Default::default(),
        })
    }
    pub(crate) fn count(&self) -> usize {
        (self.frames - 1) * self.n
    }
    fn frame(&self, b: &mut Bits, h: &mut History, render: bool) -> Option<Vec<[f64; 2]>> {
        let mut out = vec![[0.; 2]; if render { 2 * self.n } else { 0 }];
        let mut pos = 0;
        while pos < self.n {
            let (prev, shift) = match h.sizes {
                Some(pair) => pair,
                None => (b.get(self.size_bits)?, b.get(self.size_bits)?),
            };
            let next = b.get(self.size_bits)?;
            let window = self.windows.get(shift)?;
            let n = window.len();
            if pos + n > self.n {
                return None;
            }
            let left = self.windows.get(prev.max(shift))?;
            let right = self.windows.get(next.max(shift))?;
            let block = self.block(b, h, n, render)?;
            if render {
                // Centre each taper on the overlap with the shorter neighbour.
                let offset = pos + (self.n - n) / 2;
                for (i, pair) in block.iter().enumerate() {
                    let (taper, j) = if i < n {
                        (left, i)
                    } else {
                        (right, 2 * n - 1 - i)
                    };
                    let start = (n - taper.len()) / 2;
                    if j < start {
                        continue;
                    }
                    let weight = taper.get(j - start).copied().unwrap_or(1.);
                    for c in 0..2 {
                        out[offset + i][c] += pair[c] * weight
                    }
                }
            }
            h.sizes = Some((shift, next));
            pos += n;
        }
        Some(out)
    }
    fn block(
        &self,
        b: &mut Bits,
        h: &mut History,
        n: usize,
        render: bool,
    ) -> Option<Vec<[f64; 2]>> {
        let stereo = self.channels == 2;
        let ms = stereo && b.flag()?;
        let used = [b.flag()?, stereo && b.flag()?];
        let mut out = vec![[0.; 2]; if render { n * 2 } else { 0 }];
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
        let scales = &mut h.scales;
        let fresh = n == self.n || b.flag()?;
        let bands = if n == self.n {
            &self.bands[..]
        } else {
            short_bands(self.rate, n)?
        };
        for c in 0..self.channels {
            if !used[c] || !fresh {
                continue;
            }
            scales[c].clear();
            let mut exp = 36i32;
            for &end in bands {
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
                let mut spectrum = vec![0.; if render { n } else { 0 }];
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
                    if render {
                        let exponent = scales[c][k * scales[c].len() / n];
                        spectrum[k] =
                            sign * mag as f64 * level * 10f64.powf((exponent - peak) as f64 / 16.);
                    }
                    k += 1;
                }
                if render {
                    for (j, x) in aac::inverse(&spectrum).into_iter().enumerate() {
                        out[j][c] = x * 2.;
                    }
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
        &mut self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        sample: usize,
    ) -> Option<()> {
        self.range(r, base, m, sample / self.n, 16)
    }
    fn range(
        &mut self,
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
        let target = if self.starts.is_empty() {
            first + 1
        } else {
            self.starts
                .partition_point(|&(f, _)| f <= first + 1)
                .saturating_sub(1)
        };
        let (mut packet, mut history) = if self.size_bits == 0 {
            (target, History::default())
        } else {
            self.checkpoints
                .range(..=target)
                .next_back()
                .map(|(&i, h)| (i, h.clone()))
                .unwrap_or_default()
        };
        let mut frame = if self.starts.is_empty() {
            packet
        } else {
            self.starts[packet].0
        };
        let end = (first + 1 + blocks).min(self.frames);
        let mut previous: Vec<[f64; 2]> = Vec::new();
        let mut bytes = vec![0; self.stride];
        let mut continuation = vec![0; self.stride];
        let offset = packet;
        r.seek(SeekFrom::Start(
            base.checked_add((offset * self.stride) as u64)?,
        ))
        .ok()?;
        while frame <= end {
            crate::index::active()?;
            if self.size_bits > 0
                && packet.is_multiple_of(128)
                && self.checkpoints.len() < 4096
                && blocks < self.frames
            {
                self.checkpoints
                    .entry(packet)
                    .or_insert_with(|| history.clone());
            }
            if !self.starts.is_empty() {
                history.sizes = None
            }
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
                }
            }
            packet += 1;
            let mut bits = Bits {
                data: &bytes,
                pos: start,
                end: limit,
            };
            while frame < next && frame <= end {
                let current = if frame == self.frames {
                    vec![[0.; 2]; self.n]
                } else {
                    self.frame(&mut bits, &mut history, frame >= first + 1)?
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
    let mut track = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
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
    assert!(
        t.frame(&mut Bits::new(&[255]), &mut History::default(), true)
            .is_none()
    );
    assert!(Track::new(&fmt, 743 * 8 - 1, &mut Cursor::new([]), 0).is_none());
    for flags in [0, 2, 3, 4, 7] {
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
