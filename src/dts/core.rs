// The core: up to five full channels and a low frequency channel, and its
// extensions for more channels (XCH, XXCH), bits (XBR) and bands (X96).
use super::{
    bits::{self, SELECTIONS, crc},
    synth::{self, Synthesis, clip, mul},
    tables::*,
};
use crate::{bits::Bits, demux::number};
use std::ops::Range;
mod extension;
mod frame;
mod wide;
/// Speakers by the bit numbers of a DTS channel mask.
pub const C: u8 = 0;
pub const L: u8 = 1;
pub const R: u8 = 2;
pub const LS: u8 = 3;
pub const RS: u8 = 4;
pub const LFE: u8 = 5;
pub const CS: u8 = 6;
pub const LSS: u8 = 9;
pub const RSS: u8 = 10;
/// Channels of a frame, including one extension set.
pub const CHANNELS: usize = 8;
const BANDS: usize = 32;
/// Samples of a band that predict those of the next frame.
const PAST: usize = 4;
const STRIDE: usize = PAST + 128;
const RATES: [u32; 16] = [
    0, 8000, 16000, 32000, 0, 0, 11025, 22050, 44100, 0, 0, 12000, 24000, 48000, 0, 0,
];
/// Speakers of the arrangements 0 to 9 in coding order.
const LAYOUTS: [&[u8]; 10] = [
    &[C],
    &[L, R],
    &[L, R],
    &[L, R],
    &[L, R],
    &[C, L, R],
    &[L, R, CS],
    &[C, L, R, CS],
    &[L, R, LS, RS],
    &[C, L, R, LS, RS],
];
/// Bits per sample for two block codes, by quantizer.
const BLOCKS: [usize; 8] = [0, 7, 10, 12, 13, 15, 17, 19];

#[derive(Default)]
pub struct Header {
    crc: bool,
    /// Samples of each band.
    blocks: usize,
    pub size: usize,
    mode: usize,
    pub rate: u32,
    lossless: bool,
    drc: bool,
    time: bool,
    aux: bool,
    extension: Option<usize>,
    /// Check words after every part of a subframe.
    checks: bool,
    low: usize,
    history: bool,
    perfect: bool,
    /// The surround channels contain a rear centre.
    es: bool,
    pub depth: usize,
    differences: [bool; 2],
}
impl Header {
    pub fn read(b: &mut Bits) -> Option<Self> {
        if b.get(32)? != 0x7ffe8001 {
            return None;
        }
        // Termination frames may announce fewer samples in their last block.
        b.skip(1)?;
        if b.get(5)? != 31 {
            return None;
        }
        let crc = b.flag()?;
        let blocks = b.get(7)? + 1;
        let size = b.get(14)? + 1;
        let mode = b.get(6)?;
        let rate = RATES[b.get(4)?];
        let pace = b.get(5)?;
        if blocks % 8 != 0 || size < 96 || mode >= LAYOUTS.len() || rate == 0 || b.flag()? {
            return None;
        }
        let mut header = Self {
            crc,
            blocks,
            size,
            mode,
            rate,
            lossless: pace == 31,
            ..Self::default()
        };
        header.options(b)?;
        Some(header)
    }

    fn options(&mut self, b: &mut Bits) -> Option<()> {
        self.drc = b.flag()?;
        self.time = b.flag()?;
        self.aux = b.flag()?;
        b.skip(1)?;
        let kind = b.get(3)?;
        self.extension = b.flag()?.then_some(kind);
        self.checks = b.flag()?;
        self.low = b.get(2)?;
        self.history = b.flag()?;
        if self.crc {
            b.skip(16)?
        }
        self.perfect = b.flag()?;
        b.skip(6)?;
        let depth = b.get(3)?;
        self.differences = [b.flag()?, b.flag()?];
        // Dialogue normalisation is left to the listener.
        b.skip(4)?;
        self.es = depth & 1 != 0;
        self.depth = [16, 16, 20, 20, 0, 24, 24, 0][depth];
        (self.low < 3 && self.depth != 0).then_some(())
    }
    pub fn samples(&self) -> usize {
        self.blocks * 32
    }
    pub fn mask(&self) -> u32 {
        let list = LAYOUTS[self.mode].iter().fold(0, |m, s| m | 1 << s);
        list | u32::from(self.low > 0) << LFE
    }
}
/// How the parts of a channel are coded, and its parameters in a subframe.
#[derive(Clone)]
struct Channel {
    bands: usize,
    /// First band made of stored shapes.
    shapes: usize,
    /// Channel that lends its upper bands, counted from one.
    source: usize,
    transients: usize,
    scale_book: usize,
    allocation_book: usize,
    joint_book: usize,
    books: [usize; 10],
    adjust: [i64; 10],
    predictors: [Option<u16>; 64],
    quantizers: [u8; 64],
    scales: [[i32; 2]; 64],
    joint: [i32; 64],
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            bands: 0,
            shapes: 0,
            source: 0,
            transients: 0,
            scale_book: 0,
            allocation_book: 0,
            joint_book: 0,
            books: [0; 10],
            adjust: [1 << 22; 10],
            predictors: [None; 64],
            quantizers: [0; 64],
            scales: [[0; 2]; 64],
            joint: [0; 64],
        }
    }
}
fn scale(b: &mut Bits, book: usize, index: &mut i32) -> Option<i32> {
    if book < 5 {
        *index += b.prefix(bits::scales(book))?
    } else {
        *index = b.number(book + 1)?
    }
    let i = usize::try_from(*index).ok()?;
    if book > 5 {
        FINE_SCALES.get(i).copied()
    } else {
        SCALES.get(i).copied()
    }
}
/// The same for the upper bands of another channel.
fn ratios(b: &mut Bits, list: &mut [Channel], base: usize) -> Option<()> {
    for ch in list[base..].iter_mut().filter(|c| c.source > 0) {
        ch.joint_book = b.get(3).filter(|&v| v < 7)?
    }
    for i in base..list.len() {
        let Some(source) = list[i].source.checked_sub(1) else {
            continue;
        };
        let end = list[source].bands;
        let ch = &mut list[i];
        for k in ch.bands..end {
            let book = ch.joint_book;
            let index = if book < 5 {
                b.prefix(bits::scales(book))?
            } else {
                b.number(book + 1)?
            };
            ch.joint[k] = *JOINT_SCALES.get(usize::try_from(index + 64).ok()?)?
        }
    }
    Some(())
}
fn predictors(b: &mut Bits, list: &mut [Channel], from: usize) -> Option<()> {
    for ch in list.iter_mut() {
        for k in from..ch.bands {
            ch.predictors[k] = b.flag()?.then_some(0)
        }
    }
    for ch in list {
        let list = &mut ch.predictors[from.min(ch.bands)..ch.bands];
        for p in list.iter_mut().flatten() {
            *p = b.get(12)? as u16
        }
    }
    Some(())
}
/// Two numbers of 10 to 19 bits hold four samples each.
fn blocks(b: &mut Bits, quantizer: usize, out: &mut [i32; 8]) -> Option<()> {
    let levels = LEVELS[quantizer];
    for half in out.as_chunks_mut::<4>().0 {
        half[0] = b.number(BLOCKS[quantizer])?
    }
    for half in out.as_chunks_mut::<4>().0 {
        let mut code = half[0];
        for v in half {
            *v = code % levels - levels / 2;
            code /= levels
        }
        if code != 0 {
            return None;
        }
    }
    Some(())
}
/// Eight samples of a band. Returns whether they had prefix codes.
fn samples(
    b: &mut Bits,
    quantizer: usize,
    books: &[usize; 10],
    out: &mut [i32; 8],
) -> Option<bool> {
    if (1..=10).contains(&quantizer) {
        let book = books[quantizer - 1];
        if book < SELECTIONS[quantizer - 1] {
            let book = bits::samples(quantizer - 1, book);
            for v in out {
                *v = b.prefix(book)?
            }
            return Some(true);
        }
        if quantizer < 8 {
            blocks(b, quantizer, out)?;
            return Some(false);
        }
    }
    for v in out {
        *v = b.signed(quantizer - 3)?
    }
    Some(false)
}
/// Scale quantized samples. The product keeps 23 bits.
fn restore<const ADD: bool>(x: &[i32; 8], step: i32, scale: i32, out: &mut [i32]) {
    let mut factor = step as i64 * scale as i64;
    let extra = if factor > 1 << 23 {
        (factor >> 23).ilog2() + 1
    } else {
        0
    };
    factor >>= extra;
    for (out, &x) in out.iter_mut().zip(x) {
        let v = clip(synth::round(x as i64 * factor, 22u32.saturating_sub(extra)));
        *out = if ADD { *out + v } else { v }
    }
}
/// Undo the prediction from the four samples before each one.
fn predict(index: u16, out: &mut [i32]) {
    let c = &TABLES.predictors[index as usize];
    for i in PAST..out.len() {
        let sum = (0..PAST).map(|k| c[k] as i64 * out[i - 1 - k] as i64).sum();
        out[i] = clip(out[i] + clip(synth::round(sum, 13)))
    }
}
fn shape(b: &mut Bits, scale: i32, out: &mut [i32]) -> Option<()> {
    let shape = &TABLES.shapes[b.get(10)?];
    for (out, &v) in out.iter_mut().zip(shape) {
        *out = clip((v * scale + 8) >> 4)
    }
    Some(())
}
/// Samples of all bands of all channels, each after those of the past.
struct Field {
    data: Vec<i32>,
    bands: usize,
}
impl Field {
    fn new(bands: usize) -> Self {
        Self {
            data: vec![0; CHANNELS * bands * STRIDE],
            bands,
        }
    }
    fn band(&mut self, channel: usize, band: usize) -> &mut [i32] {
        &mut self.data[(channel * self.bands + band) * STRIDE..][..STRIDE]
    }
    fn value(&self, channel: usize, band: usize, i: usize) -> i32 {
        self.data[(channel * self.bands + band) * STRIDE + PAST + i]
    }
    fn forget(&mut self) {
        for band in self.data.as_chunks_mut::<STRIDE>().0.iter_mut() {
            band[..PAST].fill(0)
        }
    }
    /// After a channel is complete: keep its last samples, clear idle bands.
    fn settle(&mut self, list: &[Channel], base: usize, from: usize, blocks: usize) {
        for i in base..list.len() {
            let end = match list[i].source {
                0 => list[i].bands,
                n => list[i].bands.max(list[n - 1].bands),
            };
            for k in 0..self.bands {
                let band = self.band(i, k);
                if (from..end).contains(&k) {
                    band.copy_within(blocks..blocks + PAST, 0)
                } else {
                    band.fill(0)
                }
            }
        }
    }
    /// Prediction and shared bands of one subframe.
    fn finish(&mut self, list: &[Channel], base: usize, from: usize, range: Range<usize>) {
        for (i, ch) in list.iter().enumerate().skip(base) {
            for (k, &predictor) in ch.predictors.iter().enumerate().take(ch.bands).skip(from) {
                if let Some(p) = predictor {
                    predict(p, &mut self.band(i, k)[range.start..range.end + PAST])
                }
            }
        }
        for (i, ch) in list.iter().enumerate().skip(base) {
            let Some(source) = ch.source.checked_sub(1) else {
                continue;
            };
            for (k, &ratio) in ch
                .joint
                .iter()
                .enumerate()
                .take(list[source].bands)
                .skip(ch.bands)
            {
                for j in range.clone() {
                    let v = clip(mul(self.value(source, k, j), ratio, 17));
                    self.band(i, k)[PAST + j] = v
                }
            }
        }
    }
}
/// Where the channels of the XXCH extension belong.
#[derive(Default)]
struct More {
    width: usize,
    core: u32,
    mask: u32,
    /// Reciprocal of the gain of a downmix within the core, or zero.
    gain: i32,
    /// Channel of the extension, speaker of the core and coefficient.
    mix: Vec<(usize, u8, i32)>,
}
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Core,
    Rear,
    More,
}
pub struct Core {
    pub header: Option<Header>,
    channels: Vec<Channel>,
    /// Channels of the frame without its extensions.
    own: usize,
    subframes: usize,
    /// Parts of eight samples in each subframe.
    parts: [usize; 16],
    transients: Vec<[[u8; BANDS]; CHANNELS]>,
    field: Field,
    low: [i32; 8 + 128 / 2],
    more: Option<More>,
    rear: bool,
    /// Extensions with a place within the core.
    found: Option<(usize, usize)>,
    /// Channels and samples of the bands from 48 kHz up.
    high: Option<Field>,
    high_channels: Vec<Channel>,
    active: usize,
    seed: u32,
    synthesis: Vec<Synthesis>,
    last: i32,
    doubled: bool,
    /// Kind of the extensions decoded with the last frame.
    pub xbr: bool,
}
/// Output of the filter banks by speaker.
pub struct Sound {
    pub rate: u32,
    pub channels: Vec<(u8, Vec<i32>)>,
}
impl Sound {
    pub fn get(&self, speaker: u8) -> Option<&Vec<i32>> {
        self.channels.iter().find(|c| c.0 == speaker).map(|c| &c.1)
    }
    /// A pair of side channels may go by its name for the core.
    pub fn alias(&self, speaker: u8) -> Option<&Vec<i32>> {
        self.get(speaker).or_else(|| match speaker {
            LSS => self.get(LS),
            RSS => self.get(RS),
            _ => None,
        })
    }
    fn pair(&mut self, a: u8, b: u8, f: impl Fn(&mut i32, &mut i32)) {
        let at = |s| self.channels.iter().position(|c| c.0 == s);
        let (Some(i), Some(k)) = (at(a), at(b)) else {
            return;
        };
        let mut other = std::mem::take(&mut self.channels[k].1);
        for (a, b) in self.channels[i].1.iter_mut().zip(&mut other) {
            f(a, b)
        }
        self.channels[k].1 = other
    }
}
impl Default for Core {
    fn default() -> Self {
        Self {
            header: None,
            channels: vec![],
            own: 0,
            subframes: 0,
            parts: [0; 16],
            transients: vec![[[0; BANDS]; CHANNELS]; 16],
            field: Field::new(BANDS),
            low: [0; 72],
            more: None,
            rear: false,
            found: None,
            high: None,
            high_channels: vec![],
            active: 0,
            seed: 1,
            synthesis: vec![Synthesis::default(); CHANNELS],
            last: 0,
            doubled: false,
            xbr: false,
        }
    }
}
mod decoding;
fn width(quantizer: usize) -> usize {
    [1, 2, 2, 2, 2, 3, 3, 3, 3, 3][quantizer]
}
#[cfg(test)]
mod tests;
