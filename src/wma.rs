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
mod envelope;
use envelope::envelope;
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
mod packets;
impl Track {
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
                    self.frame(&mut bits, &mut history, frame > first)?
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
