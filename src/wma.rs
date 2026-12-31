// WMA Standard blocks. The run/level prefix maps (books 89
// and 90, 108 through 111) were measured with synthetic single-coefficient test packets.
// Values 0 and 1 terminate and escape, respectively. The remaining
// entries pack a run and an 8-bit (9-bit for 108..111) magnitude, plus
// one. Book 17 is the AAC scale VLC and 112 codes high-band gain deltas.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

mod block;
mod setup;
#[cfg(test)]
mod tests;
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
        for pair in roots.as_chunks::<2>().0 {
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
    pub(crate) fn load(
        &mut self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        sample: usize,
    ) -> Option<()> {
        self.range(r, base, m, sample / self.n, 16)
    }

    fn checkpoint(&self, first: usize) -> (usize, History) {
        // Two startup blocks are discarded. Each retained block overlaps
        // exactly one predecessor. At EOF only its windowed tail remains.
        let target = if self.starts.is_empty() {
            first + 1
        } else {
            self.starts
                .partition_point(|&(f, _)| f <= first + 1)
                .saturating_sub(1)
        };
        if self.size_bits == 0 && self.noise.is_none() {
            (target, History::default())
        } else {
            self.checkpoints
                .range(..=target)
                .next_back()
                .map(|(&i, h)| (i, h.clone()))
                .unwrap_or_default()
        }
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

        let (mut packet, mut history) = self.checkpoint(first);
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
