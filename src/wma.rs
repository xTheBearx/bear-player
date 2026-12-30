// WMA Standard blocks. The run/level prefix maps (books 89
// and 90, 108 through 111) were measured with synthetic single-coefficient test packets.
// Values 0 and 1 terminate and escape, respectively. The remaining
// entries pack a run and an 8-bit (9-bit for 108..111) magnitude, plus
// one. Book 17 is the AAC scale VLC and 112 codes high-band gain deltas.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

#[derive(Default, Clone)]
struct History {
    noise_pos: usize,
    active_blocks: usize,
    retained: [Vec<f64>; 2],
    sizes: Option<(usize, usize)>,
    scales: [Vec<f32>; 2],
}
// Line spectral pair coordinates measured by fitting normalized spectral
// envelopes from synthetic flat-spectrum packets. Each row is indexed by
// the transmitted 3 or 4 bits. The order on the wire is significant.
const LSP: [&[f64]; 10] = [
    &[
        1.987328781,
        1.979445333,
        1.971790889,
        1.962605475,
        1.950383815,
        1.933361183,
        1.907192387,
        1.861914159,
    ],
    &[
        1.972599967,
        1.960831646,
        1.949825919,
        1.938061610,
        1.925166115,
        1.910102028,
        1.892323261,
        1.871498110,
        1.845648185,
        1.813580662,
        1.776200673,
        1.732652690,
        1.679078592,
        1.609590816,
        1.508296575,
        1.331203347,
    ],
    &[
        1.901091247,
        1.864824332,
        1.834196767,
        1.801684534,
        1.766501232,
        1.728163268,
        1.685027028,
        1.637382552,
        1.585015827,
        1.517951896,
        1.436799105,
        1.339505800,
        1.241762074,
        1.122607204,
        0.967496696,
        0.740482678,
    ],
    &[
        1.769438626,
        1.678224696,
        1.599463704,
        1.535605808,
        1.474708005,
        1.412101658,
        1.345095428,
        1.273395095,
        1.193038158,
        1.097651757,
        0.988187230,
        0.872394509,
        0.743691789,
        0.597681894,
        0.431686390,
        0.179770307,
    ],
    &[
        1.434283551,
        1.320383619,
        1.210740902,
        1.105779996,
        1.005617520,
        0.903359312,
        0.804374978,
        0.707096749,
        0.604274078,
        0.498140540,
        0.385095426,
        0.271068008,
        0.144074178,
        0.002199110,
        -0.167251386,
        -0.369360882,
    ],
    &[
        0.998956856,
        0.841881683,
        0.707537407,
        0.579066044,
        0.470555712,
        0.369669753,
        0.268266526,
        0.171633873,
        0.072084030,
        -0.030629268,
        -1.400374124,
        -0.251289580,
        -0.372139227,
        -0.510756323,
        -0.648875046,
        -0.803080271,
    ],
    &[
        0.265152798,
        0.063135640,
        -0.088720704,
        -0.211035469,
        -0.310696755,
        -0.396803069,
        -0.472234667,
        -0.541671207,
        -0.614447296,
        -0.689433443,
        -0.765802028,
        -0.851700783,
        -0.952890575,
        -1.065147042,
        -1.205107000,
        -1.376177289,
    ],
    &[
        -0.539402925,
        -0.737709209,
        -0.884248677,
        -1.011179270,
        -1.133890861,
        -1.268300662,
        -1.420419675,
        -1.620339094,
        -1.101588037,
        -1.165125525,
        -1.233371127,
        -1.304143936,
        -1.376633038,
        -1.468538306,
        -1.576257699,
        -1.668936285,
    ],
    &[
        -0.386019815,
        -0.560093433,
        -0.669784746,
        -0.760284586,
        -0.838460570,
        -0.908680799,
        -0.974088705,
        -1.036949548,
    ],
    &[
        -1.561449874,
        -1.659440239,
        -1.726896853,
        -1.778577489,
        -1.822030109,
        -1.862200680,
        -1.902839773,
        -1.948204688,
    ],
];
fn envelope(b: &mut Bits, frame: usize, n: usize, out: &mut Vec<f32>) -> Option<()> {
    let mut roots = [0.; 10];
    for (root, book) in roots.iter_mut().zip(LSP) {
        *root = book[b.get(book.len().ilog2() as usize)?];
    }
    // Short transforms sample the beginning of the full frame grid.
    for i in 0..n {
        let x = 2. * (std::f64::consts::PI * i as f64 / frame as f64).cos();
        let (mut even, mut odd) = (1., 1.);
        for pair in roots.chunks_exact(2) {
            even *= x - pair[0];
            odd *= x - pair[1];
        }
        let power = (2. + x) * even * even + (2. - x) * odd * odd;
        let scale = power.sqrt().sqrt().recip() as f32;
        if !scale.is_finite() {
            return None;
        }
        out.push(scale)
    }
    Some(())
}
const CRITICAL_HZ: [usize; 25] = [
    100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150, 3700,
    4400, 5300, 6400, 7700, 9500, 12000, 15500, 24500,
];

// Alternate WMA1 envelope measured using isolated exponent steps.
// Short windows start with four-bin bands. For a full window the
// leading widths follow the smallest enabled transform's grid, using
// four bins when adjacent frequencies round to the same edge.
fn alternate_grid(rate: usize, full: usize, shift: usize, max_shift: usize) -> Vec<usize> {
    let n = full >> shift;
    let mut ends = Vec::new();
    let mut edge = 0;
    if shift == 0 {
        let shortest = full >> max_shift;
        let mut previous = 0;
        for hz in CRITICAL_HZ {
            let pos = ((2 * shortest * hz + rate / 2) / rate).min(shortest);
            edge += if pos == previous { 4 } else { pos - previous };
            ends.push(edge);
            previous = pos;
            if pos == shortest {
                break;
            }
        }
    }
    // Step probes at 44.1 kHz gave 126, 101, 76, 51 and 26 deltas
    // before the final band. Smaller transforms may fill sooner.
    let limit = 126 - CRITICAL_HZ.len() * shift;
    while ends.len() < limit && edge + 4 < n {
        edge += 4;
        ends.push(edge);
    }
    ends.push(n);
    ends
}
fn grid(rate: usize, n: usize, v1: bool) -> Vec<usize> {
    let mut bands = vec![];
    for hz in CRITICAL_HZ {
        let step = if v1 { 1 } else { 4 };
        let edge = ((2 * n * hz + rate * step / 2) / (rate * step) * step).min(n);
        if edge > bands.last().copied().unwrap_or(0) {
            bands.push(edge)
        }
        if edge == n {
            break;
        }
    }
    bands
}
// Short-block exponent band ends, measured with stepped exponents
// and a uniform spectrum. Other sizes use the frequency grid above.
fn short_bands(rate: usize, n: usize) -> Option<&'static [usize]> {
    Some(match (rate, n) {
        (44100 | 48000, 128) => &[4, 8, 12, 16, 20, 28, 36, 44, 56, 72, 92, 128],
        (32000, 128) => &[4, 8, 16, 20, 24, 36, 52, 76, 96, 124, 128],
        (22050 | 24000, 128) => &[4, 12, 16, 24, 32, 44, 64, 88, 112, 128],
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
        (22050 | 24000, 512) => &[
            4, 8, 12, 20, 24, 28, 36, 44, 52, 60, 68, 80, 92, 108, 124, 148, 172, 204, 248, 296,
            356, 440, 512,
        ],
        (22050 | 24000, 256) => &[4, 12, 20, 24, 36, 48, 64, 88, 104, 124, 148, 180, 220, 256],
        (8000, 256) => &[
            8, 12, 20, 24, 32, 40, 48, 60, 68, 80, 96, 112, 128, 148, 172, 200, 236, 256,
        ],

        _ => return None,
    })
}
// One cycle of normalized WMA dither in our inverse transform's polarity.
static NOISE: std::sync::LazyLock<Vec<f64>> = std::sync::LazyLock::new(|| {
    let mut seed = 1u32;
    (0..8192)
        .map(|_| {
            seed = seed.wrapping_mul(314159).wrapping_add(1);
            -(seed as i32 as f64) * 3f64.sqrt() / 2147483648.
        })
        .collect()
});
// Substituted bands occupy no run/level positions. Restore them while
// reading the compacted values from right to left, then add dither at
// the absolute transform bin. Gain is relative to the last replaced band.
fn substitute(
    spectrum: &mut [f64],
    stop: usize,
    bands: &[(usize, usize, i32)],
    start: usize,
    level: f64,
    normalization: f64,
    dither: f64,
    scale: impl Fn(usize) -> f64,
) {
    let energy = |&(a, b, _): &(usize, usize, i32)| {
        (a..b).map(|i| scale(i).powi(2)).sum::<f64>() / (b - a) as f64
    };
    let reference = bands.last().map(energy).unwrap_or(1.);
    let mut source = stop - bands.iter().map(|(a, b, _)| b - a).sum::<usize>();
    let noise = |j: usize| NOISE[(start + j) % 8192];
    let mut j = stop;
    for band in bands.iter().rev() {
        let &(a, b, gain) = band;
        while j > b {
            j -= 1;
            source -= 1;
            spectrum[j] = (spectrum[source] + noise(j) * dither) * level * scale(j);
        }
        let weight =
            (energy(band) / reference).sqrt() * 10f64.powf(gain as f64 / 20.) * normalization;
        while j > a {
            j -= 1;
            spectrum[j] = noise(j) * weight * scale(j)
        }
    }
    for (i, x) in spectrum[..j].iter_mut().enumerate() {
        *x = (*x + noise(i) * dither) * level * scale(i);
    }
    let tail = level * scale(stop - 1) * dither;
    for (i, x) in spectrum[stop..].iter_mut().enumerate() {
        *x = noise(i + stop) * tail
    }
}
pub(crate) struct Track {
    book: usize,
    noise: Option<usize>,
    lsp: bool,
    compact_noise: bool,
    probe_at: Option<usize>,
    alternate: Vec<Vec<usize>>,
    rate: usize,
    channels: usize,
    stride: usize,
    frames: usize,
    // First coded frame and bit offset of each superframe.
    starts: Vec<(usize, usize)>,
    header_bits: usize,
    n: usize,
    v1: bool,
    bands: Vec<Vec<usize>>,
    windows: Vec<Vec<f64>>,
    size_bits: usize,
    checkpoints: std::collections::BTreeMap<usize, History>,
}
pub(crate) fn frame_samples(rate: usize, v1: bool) -> Option<usize> {
    Some(match rate {
        8000 | 11025 | 12000 | 16000 => 512,
        24000 | 32000 if v1 => 1024,
        22050 => 1024,
        24000 | 32000 | 44100 | 48000 => 2048,
        _ => return None,
    })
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
        // Some fixed-window LSP streams carry just WAVEFORMAT or
        // WAVEFORMATEX without codec data. A partial extension must
        // still fail instead of being mistaken for the default mode.
        let flags = if fmt.len() == 16 || (fmt.len() == 18 && short(fmt, 16)? == 0) {
            0
        } else {
            let extra = short(fmt, 16)?;
            let options = short(fmt.get(18..18 + extra)?, if v1 { 2 } else { 4 })?;
            // With extended WMA2 codec data, 0x0d signals fixed VLC
            // blocks. The compact six-byte form uses variable blocks.
            if !v1 && extra >= 8 && options == 0x0d {
                1
            } else if options & 4 == 0 {
                options & 3
            } else {
                // Higher bits do not change the format.
                options & 31
            }
        };
        if !(1..=2).contains(&channels) || stride == 0 || !bytes.is_multiple_of(stride as u64) {
            return None;
        }
        let n = frame_samples(rate, v1)?;
        let bitrate = le(fmt, 8)? as u64 * 8;
        // WMA selects a pair of run/level tables using the bit budget
        // per channel, with a stereo allowance for mid/side coding.
        let budget = bitrate * if channels == 2 { 80 } else { 100 };
        let hz = rate as u64;
        if bitrate < 8000 {
            return None;
        }
        let book = if rate < 32000 || budget >= 116 * hz {
            89
        } else if budget >= 72 * hz {
            110
        } else {
            108
        };
        // Start of the first replaceable band, as a percentage of Nyquist.
        // WMA2 groups nearby rates. Version 1 uses exact rate matches.
        let noise_rate = if v1 {
            rate
        } else {
            match rate {
                12000 => 11025,
                24000 | 32000 => 22050,
                48000 => 44100,
                _ => rate,
            }
        };
        let noise = match noise_rate {
            8000 if bitrate * 8 <= 5 * hz * channels as u64 => Some(50),
            8000 if bitrate * 4 <= 3 * hz * channels as u64 => Some(65),
            11025 => Some(70),
            16000 if bitrate * 2 <= hz * channels as u64 => Some(30),
            16000 => Some(50),
            22050 if budget < 116 * hz => Some(if budget >= 72 * hz { 70 } else { 60 }),
            12000 | 24000 | 32000 | 48000 if bitrate * 5 < 3 * hz * channels as u64 => Some(50),
            12000 | 24000 | 32000 | 48000 if bitrate * 5 < 4 * hz * channels as u64 => Some(60),
            12000 | 24000 | 32000 | 48000 => Some(75),
            44100 if budget < 61 * hz => Some(40),
            _ => None,
        };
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
                // A first packet with one start may contain only the head of
                // the first frame. The continuation is read from packet two.
                if count == 0 || start > stride * 8 {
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
        let mut track = Self {
            compact_noise: false,
            probe_at: None,
            alternate: Vec::new(),
            book,
            noise,
            lsp: flags & 1 == 0,
            n,
            channels,
            rate,
            stride,
            frames,
            starts,
            header_bits,
            v1,
            bands: (0..=max_shift)
                .map(|shift| {
                    let size = n >> shift;
                    if shift > 0 && !v1 {
                        if let Some(edges) = short_bands(rate, size) {
                            return edges.to_vec();
                        }
                    }
                    grid(rate, size, v1)
                })
                .collect(),
            windows: (0..=max_shift)
                .map(|s| aac::window(n >> s, false))
                .collect(),
            size_bits: if max_shift == 0 {
                0
            } else {
                max_shift.ilog2() as usize + 1
            },
            checkpoints: Default::default(),
        };
        if v1 && (!track.lsp || noise.is_some()) && max_shift > 0 {
            r.seek(SeekFrom::Start(base)).ok()?;
            track.select_layout(r, 0, &History::default())?;
        }
        Some(track)
    }

    // A long silent introduction is identical in both WMA1 layouts.
    // Bound each lookahead, deferring the next one until playback reaches
    // the first packet for which no decision has been made.
    fn select_layout(&mut self, r: &mut impl Read, first: usize, history: &History) -> Option<()> {
        let packets = if self.starts.is_empty() {
            self.frames
        } else {
            self.starts.len()
        };
        let remaining = packets.checked_sub(first)?;
        let limit = remaining.min(256).min((1024 * 1024) / self.stride);
        let mut probe = Vec::new();
        let mut count = limit.min(16);
        let mut alternate = Vec::new();
        if !self.lsp {
            let max_shift = self.windows.len() - 1;
            alternate = (0..=max_shift)
                .map(|shift| alternate_grid(self.rate, self.n, shift, max_shift))
                .collect();
        }
        self.probe_at = None;
        loop {
            crate::index::active()?;
            let old = probe.len();
            probe.resize(count * self.stride, 0);
            r.read_exact(&mut probe[old..]).ok()?;

            // A flat VLC envelope can also parse as a shorter envelope
            // followed by extra coefficients. Compare the same prefix in
            // both layouts until a later block breaks the tie.
            let ordinary = self.probe_activity(&probe, first, history.clone());
            self.compact_noise = self.noise.is_some();
            std::mem::swap(&mut self.alternate, &mut alternate);
            let legacy = self.probe_activity(&probe, first, history.clone());
            if ordinary.is_none() && legacy.is_some_and(|(active, _)| active >= 2) {
                return Some(());
            }
            self.compact_noise = false;
            std::mem::swap(&mut self.alternate, &mut alternate);
            let Some((active, next)) = legacy else {
                return Some(());
            };
            if count == limit {
                // Revisit silence or a lone active packet at the edge.
                // Once active output is committed, keep the ordinary
                // interpretation for the rest of an unresolved tie.
                if active < 2 && remaining > limit && next > first {
                    self.probe_at = Some(next);
                }
                return Some(());
            }
            count = (2 * count).min(limit);
        }
    }
    // Playback and layout probes must use the same bit offsets. Keep the
    // original header in place so WMA1 stereo alignment is unchanged.
    fn read_packet<'a>(
        &self,
        r: &mut (impl Read + Seek),
        packet: usize,
        bytes: &'a mut Vec<u8>,
        continuation: &mut [u8],
    ) -> Option<(Bits<'a>, usize)> {
        bytes.truncate(self.stride);
        r.read_exact(bytes).ok()?;
        if self.starts.is_empty() {
            return Some((Bits::new(bytes), packet + 1));
        }
        let start = self.starts.get(packet)?.1;
        let mut limit = self.stride * 8;
        let mut next = self.frames;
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
        Some((
            Bits {
                data: bytes,
                pos: start,
                end: limit,
            },
            next,
        ))
    }

    fn probe_activity(
        &self,
        data: &[u8],
        first: usize,
        mut history: History,
    ) -> Option<(usize, usize)> {
        let mut active = 0;
        let mut reader = Cursor::new(data);
        let mut bytes = vec![0; self.stride];
        let mut continuation = vec![0; self.stride];
        let mut frame = self.starts.get(first).map_or(first, |s| s.0);
        // In a reservoir the last packet in the probe supplies only
        // continuation bits. Its own final frame is still incomplete.
        let limit = (data.len() / self.stride).saturating_sub(usize::from(!self.starts.is_empty()));
        let mut first_active = first + limit;
        for packet in first..first + limit {
            let (mut bits, next) =
                self.read_packet(&mut reader, packet, &mut bytes, &mut continuation)?;
            if !self.starts.is_empty() {
                // The new packet repeats the preceding block size and
                // the size announced for its successor. A wrong layout
                // can consume padding as coefficients but leave a
                // contradictory transition at the next boundary.
                if let Some((prev, current)) = history.sizes.take() {
                    let mut header = bits.clone();
                    if header.get(self.size_bits) != Some(prev)
                        || header.get(self.size_bits) != Some(current)
                    {
                        return None;
                    }
                }
            }
            let before = history.active_blocks;
            while frame < next {
                self.frame(&mut bits, &mut history, false)?;
                frame += 1;
            }
            if before != history.active_blocks {
                first_active = first_active.min(packet);
                active += 1;
            }
            while bits.pos < bits.end {
                if bits.get((bits.end - bits.pos).min(24)) != Some(0) {
                    return None;
                }
            }
        }
        Some((active, first_active))
    }
    /// The first sample that begins in the block with this byte.
    pub(crate) fn at(&self, byte: u64) -> Option<usize> {
        let block = usize::try_from(byte / self.stride as u64).ok()?;
        let frame = match self.starts.is_empty() {
            true => block,
            false => self.starts.get(block)?.0,
        };
        Some(frame * self.n)
    }
    /// Take over the states that are known for a part of this stream, which
    /// begins at a byte.
    pub(crate) fn resume(&mut self, part: &Self, byte: u64) {
        let block = (byte / self.stride as u64) as usize;
        let known = part.checkpoints.iter();
        self.checkpoints
            .extend(known.map(|(i, h)| (i + block, h.clone())))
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
        h.active_blocks = h.active_blocks.wrapping_add(1);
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
        let normalization = if self.v1 { (n as f64 / 2.).sqrt() } else { 1. } / 32768.;
        let level = 10f64.powf(gain as f64 / 20.) * normalization;
        let scales = &mut h.scales;
        // Noise flags always follow the current window's frequency
        // grid, independent of which exponent envelope is in use.
        let shift = (self.n / n).ilog2() as usize;
        let bands = self.bands.get(shift)?;
        let envelope_bands = self.alternate.get(shift).unwrap_or(bands);
        // The upper coded bin is rounded once at full resolution.
        let stop = (self.n - self.n * 9 / 100) / (self.n / n);
        let compact = self.compact_noise && n < self.n;
        #[cfg(feature = "wma-trace")]
        if render && self.v1 && n < self.n {
            crate::wma_trace::record(if self.lsp {
                "wma1-short-lsp"
            } else {
                "wma1-short-vlc"
            });
            if compact {
                crate::wma_trace::record("wma1-compact-noise");
            }
            if !self.alternate.is_empty() {
                crate::wma_trace::record("wma1-alternate-vlc");
            }
        }
        let coded = if compact {
            (n * self.noise? + 50) / 100
        } else {
            stop
        };
        let filled = coded + (n - stop);
        let mut high = [vec![], vec![]];
        if let Some(percent) = self.noise.filter(|_| !compact) {
            for c in 0..self.channels {
                if used[c] {
                    let mut start = (n * percent + 50) / 100;
                    for &end in bands {
                        let end = end.min(stop);
                        if start < end {
                            if b.flag()? {
                                high[c].push((start, end, 0i32))
                            }
                            start = end;
                        }
                    }
                }
            }
            for group in &mut high {
                let mut value = 0;
                for (i, (_, _, v)) in group.iter_mut().enumerate() {
                    value = if i == 0 {
                        b.get(7)? as i32 - 19
                    } else {
                        value + b.code(112)? as i32 - 18
                    };
                    *v = value;
                }
            }
        }
        let fresh = n == self.n || b.flag()?;
        for c in 0..self.channels {
            if !used[c] || !fresh {
                continue;
            }
            scales[c].clear();
            if self.lsp {
                envelope(b, self.n, n, &mut scales[c])?;
                continue;
            }
            let mut exp = 36i32;
            for &end in envelope_bands {
                if self.v1 && scales[c].is_empty() {
                    exp = b.get(5)? as i32 + 10
                } else {
                    exp += b.code(17)? as i32 - 60;
                }
                if !(-60..=95).contains(&exp) {
                    return None;
                }
                scales[c].resize(end, 10f32.powf(exp as f32 / 16.));
            }
        }
        for c in 0..self.channels {
            if used[c] {
                let peak = scales[c].iter().copied().reduce(f32::max)? as f64;
                let reconstruct = render || self.compact_noise;
                let mut spectrum = vec![0.; if reconstruct { n } else { 0 }];
                let mut k = if self.v1 { 3 } else { 0 };
                let stop = coded - high[c].iter().map(|&(a, b, _)| b - a).sum::<usize>();
                while k < stop {
                    let (run, mag) = match b.code(self.book + usize::from(ms && c == 1))? {
                        0 => break,
                        1 => {
                            let mag = b.get(width)?;
                            // The escape field keeps its full-frame width
                            // even for a short transform. The position is
                            // still bounded by this block's coded bins.
                            (b.get(self.n.ilog2() as usize)?, mag)
                        }
                        symbol if self.book >= 108 => ((symbol - 1) >> 9, (symbol - 1) & 511),
                        symbol => ((symbol - 1) >> 8, (symbol - 1) & 255),
                    };
                    k += run;
                    if k >= stop {
                        return None;
                    }
                    let sign = if b.flag()? { -1. } else { 1. };
                    if reconstruct {
                        spectrum[k] = sign * mag as f64;
                    }
                    k += 1;
                }
                let start = h.noise_pos;
                if self.noise.is_some() {
                    h.noise_pos = (start + filled) % 8192;
                }
                if reconstruct {
                    // With no noise bands, WMA1 starts the scale envelope
                    // at its first coded bin, after the three omitted bins.
                    let scale = |j: usize| {
                        scales[c][(if self.v1 && self.noise.is_none() {
                            j.saturating_sub(3)
                        } else {
                            j
                        }) * scales[c].len()
                            / n] as f64
                            / peak
                    };
                    if self.noise.is_some() {
                        substitute(
                            &mut spectrum[..filled],
                            coded,
                            &high[c],
                            start,
                            level,
                            normalization,
                            if self.lsp { 0.04 } else { 0.02 },
                            scale,
                        );
                    } else {
                        for (i, x) in spectrum.iter_mut().enumerate() {
                            *x *= level * scale(i)
                        }
                    }
                    if self.compact_noise {
                        // After a transition to a shorter block the bins
                        // beyond its noise tail keep the most recent values
                        // at those positions. Only short windows read them.
                        let prior = &mut h.retained[c];
                        prior.resize(self.n / 2, 0.);
                        if filled < n {
                            // The inverse transform divides by its length.
                            // Store normalized values across size changes.
                            for (dst, &src) in spectrum[filled..].iter_mut().zip(&prior[filled..n])
                            {
                                *dst = src * n as f64;
                            }
                        }
                        let keep = filled.min(prior.len());
                        for (dst, &src) in prior[..keep].iter_mut().zip(&spectrum) {
                            *dst = src / n as f64;
                        }
                    }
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
        let (mut packet, mut history) = if self.size_bits == 0 && self.noise.is_none() {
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
            if (self.size_bits > 0 || self.noise.is_some())
                && packet.is_multiple_of(128)
                && self.checkpoints.len() < 4096
                && blocks < self.frames
            {
                self.checkpoints
                    .entry(packet)
                    .or_insert_with(|| history.clone());
            }
            if self.probe_at == Some(packet) && frame < self.frames {
                let position = base.checked_add((packet * self.stride) as u64)?;
                self.select_layout(r, packet, &history)?;
                r.seek(SeekFrom::Start(position)).ok()?;
            }
            if !self.starts.is_empty() {
                history.sizes = None
            }
            let (mut bits, next) = if frame < self.frames {
                self.read_packet(r, packet, &mut bytes, &mut continuation)?
            } else {
                (Bits::new(&[]), frame + 1)
            };
            packet += 1;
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

#[test]
fn legacy_noise_layout_requires_consistent_packets() {
    let mut fmt = [0u8; 22];
    fmt[..4].copy_from_slice(&[0x60, 1, 1, 0]);
    fmt[4..8].copy_from_slice(&16000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&16u16.to_le_bytes());
    fmt[16] = 4;
    fmt[20] = 12;
    let build = |packets: &[&str]| {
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
    };
    let probe = |packets: &[&str]| build(packets).0.compact_noise;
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
        let mut delayed = vec![silent; lead];
        delayed.extend([compact.as_str(), compact.as_str(), silent]);
        let (mut track, mut input) = build(&delayed);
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
