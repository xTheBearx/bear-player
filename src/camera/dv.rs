//! DV after IEC 61834, SMPTE 314M and 370M: 25, 50 and 100 Mb/s. Frames have
//! a fixed size. Pictures, sound and other data share blocks of 80 bytes.
use super::{crew, dct, each};
use crate::{Media, color::Chroma};
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

mod codes;
mod layout;
mod segment;
use codes::{CODES, FIELDS, factors};
use layout::{Canvas, segments};
#[cfg(test)]
use segment::DONE;
use segment::{Segment, segment};
/// One of the tape formats.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct System {
    pub w: usize,
    pub h: usize,
    pub chroma: Chroma,
    /// 625 lines or 50 Hz.
    pub fifty: bool,
    /// Streams of 25 Mb/s side by side.
    channels: usize,
    /// Bytes of a frame.
    pub size: usize,
    pub fps: f64,
}
impl System {
    /// Sequences of 150 blocks in a channel.
    fn sequences(self) -> usize {
        if self.fifty { 12 } else { 10 }
    }
    fn high(self) -> bool {
        self.h >= 720
    }
    /// Eight blocks belong to a macroblock of high definition, else six.
    fn blocks(self) -> usize {
        if self.high() { 8 } else { 6 }
    }
    pub fn name(self) -> &'static str {
        match (self.channels, self.high(), self.chroma) {
            (_, true, _) => "DVCPRO HD",
            (2, ..) => "DVCPRO50",
            (_, _, Chroma::C411) if self.fifty => "DVCPRO (25 Mb/s)",
            _ => "DV (25 Mb/s)",
        }
    }
}
/// Bytes that tell the format of a frame.
pub(crate) const HEAD: usize = 80 * 6;
/// Whether a frame begins here: the header block of the first sequence.
pub(crate) fn begins(b: &[u8]) -> bool {
    b.len() >= 4 && b[0] == 0x1f && b[1] & 0xf3 == 3 && b[2] == 0 && b[3] & 0x7f == 0x3f
}
/// The format of a frame from its first blocks and its size if known.
pub(crate) fn system(b: &[u8], size: Option<usize>) -> Option<System> {
    let b = b.get(..HEAD)?;
    let source = b[80 * 5 + 51];
    let kind = source & 31;
    // Some writers forget the mark in the header.
    let fifty = b[3] & 128 != 0 || kind == 0 && source & 32 != 0 && size == Some(144_000);
    // DVCPRO uses the American sampling with 625 lines as well.
    let narrow = !fifty || kind == 0 && b[4] & 7 != 0;
    let usual = if narrow { Chroma::C411 } else { Chroma::C420 };

    tape(source, fifty, usual)
}
fn tape(source: u8, fifty: bool, usual: Chroma) -> Option<System> {
    let make = |[w, h]: [usize; 2], chroma, channels, pace: f64| {
        let sequences = if fifty { 12 } else { 10 };
        let rate = if fifty { 25. } else { 30000. / 1001. };
        Some(System {
            w,
            h,
            chroma,
            fifty,
            channels,
            size: 12000 * sequences * channels,
            fps: rate * pace,
        })
    };
    let lines = if fifty { 576 } else { 480 };
    match source & 31 {
        0 => make([720, lines], usual, 1, 1.),
        1 if fifty => make([720, lines], usual, 1, 1.),
        4 => make([720, lines], Chroma::C422, 2, 1.),
        0x14 => make([if fifty { 1440 } else { 1280 }, 1080], Chroma::C422, 4, 1.),
        0x18 => make([960, 720], Chroma::C422, 2, 2.),
        // Early QuickTime left out the description of the picture.
        _ if source == 255 => make([720, lines], usual, 1, 1.),
        _ => None,
    }
}
/// The video control pack: its aspect and field bytes.
fn control(b: &[u8]) -> Option<[u8; 2]> {
    let p = b.get(80 * 5 + 53..80 * 5 + 58)?;
    (p[0] == 0x61).then_some([p[2], p[3]])
}
/// Whether the picture was made for wide screens.
pub(crate) fn wide(b: &[u8]) -> bool {
    control(b).is_some_and(|[v, _]| v & 7 == 2 || b[4] & 7 == 0 && v & 7 == 7)
}
/// Time code of the frame as recorded.
pub(crate) fn timecode(b: &[u8]) -> Option<String> {
    let p = b.get(80 + 6..80 + 11).filter(|p| p[0] == 0x13)?;
    let digits = |v: u8, tens: u8| (v >> 4 & tens) * 10 + (v & 15);
    let list = [
        digits(p[4], 3),
        digits(p[3], 7),
        digits(p[2], 7),
        digits(p[1], 3),
    ];
    if list[0] > 23 || list[1] > 59 || list[2] > 59 {
        return None;
    }
    let mark = if p[1] & 64 != 0 && b[3] & 128 == 0 {
        ';'
    } else {
        ':'
    };
    let [h, m, s, f] = list;
    Some(format!("{h:02}:{m:02}:{s:02}{mark}{f:02}"))
}
#[derive(Default)]
pub(crate) struct Decoder {
    system: Option<System>,
    factors: Vec<[i32; 64]>,
    segments: Vec<(usize, [(usize, usize); 5])>,
    out: Vec<u8>,
}

type Decoded = Vec<Vec<Option<Segment>>>;
impl Decoder {
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let last = self.system.filter(|s| s.size == data.len());
        let s = system(data, Some(data.len())).or(last)?;
        if self.system != Some(s) {
            self.system = Some(s);
            self.factors = factors(s);
            self.segments = segments(s);
            self.out = vec![128; s.chroma.samples(s.w, s.h)];
            self.out[..s.w * s.h].fill(16)
        }
        // Pictures of 720 lines take turns in filling two halves of a tape
        // frame, the second of which begins further down.
        let shifted = s.h == 720 && data[1] & 12 == 0;

        let (done, absent) = self.read_segments(s, data, m.recovery)?;
        let lost = self.paint(s, &done, shifted, absent)?;
        m.recovered += u64::from(lost);
        let flags = control(data).map_or(0, |v| v[1]);
        m.first_field = match s.h {
            720 => None,
            1080 => Some(usize::from(flags & 64 == 0)),
            _ => (flags & 16 != 0).then_some(usize::from(flags & 64 != 0)),
        };
        let mut signal = m.signal;
        if s.high() && matches!(signal.matrix, 0 | 2) {
            signal.matrix = 1
        }
        super::show(m, &self.out, (8, s.chroma, signal), (s.w, s.h))
    }

    fn read_segments(&self, s: System, data: &[u8], recovery: bool) -> Option<(Decoded, bool)> {
        // The end of the last frame of a file may be missing.
        let absent = AtomicUsize::new(0);
        let segments = self.segments.chunks(27);
        let mut done: Decoded = segments.clone().map(|_| vec![]).collect();
        let items = done.iter_mut().zip(segments).collect();
        each(
            items,
            crew(s.w * s.h),
            || (),
            |_, (done, list)| {
                for (block, _) in list {
                    let data = data.get(block * 80..block * 80 + 400);
                    let one = data.map(|b| segment(s, &self.factors, b));
                    if one.is_none() {
                        absent.fetch_add(1, Ordering::Relaxed);
                    }
                    done.push(one)
                }
            },
        );
        let absent = absent.into_inner();
        if absent > 0 && !recovery || absent == self.segments.len() {
            return None;
        }

        Some((done, absent > 0))
    }
    fn paint(&mut self, s: System, done: &Decoded, shifted: bool, mut lost: bool) -> Option<bool> {
        let (y, rest) = self.out.split_at_mut(s.w * s.h);
        let (u, v) = rest.split_at_mut(rest.len() / 2);
        let width = s.w / s.chroma.factors()?.0;
        let mut canvas = Canvas {
            planes: [y, u, v],
            strides: [s.w, width, width],
        };
        for ((_, places), one) in self.segments.iter().zip(done.iter().flatten()) {
            let Some(one) = one else { continue };
            for (i, &(x, y)) in places.iter().enumerate() {
                // What the last picture shows is the best replacement.
                if one.lost[i] {
                    lost = true;
                    continue;
                }
                let y = match shifted {
                    true if y >= 36 => y - 36,
                    true => y + 144,
                    _ => y,
                };
                let blocks = &one.blocks[i * s.blocks()..][..s.blocks()];
                canvas.macroblock(s, (x, y), blocks, one.fields[i])
            }
        }

        Some(lost)
    }
}
/// The sound inside a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Voice {
    pub rate: usize,
    /// Sample frames of this video frame.
    pub count: usize,
    /// Pairs of channels on the tape.
    pub pairs: usize,
    /// Twelve bits on a curved scale instead of sixteen.
    twelve: bool,
}
/// Bytes from the start of a frame that `voice` reads.
pub(crate) const VOICE: usize = 80 * 6 + 80 * 16 * 3 + 8;
pub(crate) fn voice(b: &[u8], s: System) -> Option<Voice> {
    // Even sequences keep the description in the fourth sound block, odd
    // ones in the first.
    let pack = (0..s.sequences()).find_map(|i| {
        let at = i * 12000 + 80 * 6 + if i % 2 == 0 { 80 * 48 } else { 0 } + 3;
        b.get(at..at + 5).filter(|p| p[0] == 0x50)
    })?;
    let low = [[1580, 1452, 1053], [1896, 1742, 1264]][usize::from(s.fifty)];
    let kind = (pack[4] >> 3 & 7) as usize;
    let twelve = match pack[4] & 7 {
        0 => false,
        1 => true,
        _ => return None,
    };
    let pairs = match pack[3] & 31 {
        0 if twelve && kind == 2 => 2,
        0 => 1,
        2 => 2,
        3 => 4,
        _ => return None,
    };
    Some(Voice {
        rate: *[48000, 44100, 32000].get(kind)?,
        count: low[kind] + (pack[1] & 63) as usize,
        pairs,
        twelve,
    })
}
impl Voice {
    pub fn bits(self) -> usize {
        if self.twelve { 12 } else { 16 }
    }
}
/// Frames of 720 lines take turns in holding the first and the last two
/// pairs of channels.
pub(crate) fn half(b: &[u8], s: System) -> usize {
    usize::from(s.h == 720 && b[1] & 12 == 0)
}
/// Twelve bits are linear near zero and coarser beyond.
fn expand(v: u16) -> i16 {
    if v == 0x800 {
        return 0;
    }
    let v = (v << 4) as i16 >> 4;
    let size = if v < 0 { !v } else { v };
    let shift = (size >> 8) - 1;
    let size = if shift > 0 {
        (size - 256 * shift) << shift
    } else {
        size
    };
    if v < 0 { !size } else { size }
}

impl Voice {
    fn pair(self, s: System, pair: usize) -> Option<(usize, std::ops::Range<usize>)> {
        let sequences = s.sequences();
        let half = sequences / 2;
        // In high definition frames of 720 lines the pairs three and four have
        // frames of their own.
        let pair = if s.h == 720 { pair % 2 } else { pair };
        let (channel, side) = if self.twelve {
            (pair / 2, pair % 2)
        } else {
            (pair, 0)
        };
        if channel >= s.channels {
            return None;
        }
        let list = if self.twelve {
            side * half..(side + 1) * half
        } else {
            0..sequences
        };
        Some((channel, list))
    }
}
/// Unpack one pair of channels of a frame.
pub(crate) fn sound(b: &[u8], pair: usize, out: &mut crate::surround::Pcm) -> Option<()> {
    let s = system(b, Some(b.len()))?;
    let v = voice(b, s)?;
    let (channel, list) = v.pair(s, pair)?;
    let start = out.len();
    out.resize(start + v.count);
    let out = &mut out[start..];
    for i in list {
        let at = (channel * s.sequences() + i) * 12000;
        if let Some(bytes) = b.get(at..) {
            s.sound_sequence(bytes, i, v.twelve, out)
        }
    }
    Some(())
}
impl System {
    fn sound_sequence(self, b: &[u8], i: usize, twelve: bool, out: &mut [[f32; 2]]) {
        let half = self.sequences() / 2;
        let (step, turn) = if self.fifty {
            (36, [0, 26, 16])
        } else {
            (30, [0, 20, 10])
        };
        for j in 0..9 {
            let at = (6 + j * 16) * 80 + 8;
            let Some(data) = b.get(at..at + 72) else {
                continue;
            };
            // Samples are spread so that a scratch leaves neighbours.
            let first = (6 * (i % half) + turn[j / 3]) % step + j % 3 * step;

            let put = |k: usize, side: usize, v: i16| {
                // Pairs of samples alternate, two at a time.
                let place = first + k * step * 3;
                if let Some(o) = out.get_mut(place / 2) {
                    o[side] = v as f32 / 32768.
                }
            };

            unpack(data, twelve, i / half, put)
        }
    }
}
fn unpack(data: &[u8], twelve: bool, channel: usize, mut put: impl FnMut(usize, usize, i16)) {
    if twelve {
        for (k, d) in data.as_chunks::<3>().0.iter().enumerate() {
            let low = [d[2] >> 4, d[2] & 15];
            for side in 0..2 {
                let v = (d[side] as u16) << 4 | low[side] as u16;
                put(k, side, expand(v))
            }
        }
    } else {
        for (k, d) in data.as_chunks::<2>().0.iter().enumerate() {
            let v = i16::from_be_bytes(*d);
            put(k, channel, if v == i16::MIN { 0 } else { v })
        }
    }
}
#[cfg(test)]
mod tests;
