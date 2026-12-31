// The core: up to five full channels and a low frequency channel, and its
// extensions for more channels (XCH, XXCH), bits (XBR) and bands (X96).
use super::{
    bits::{self, SELECTIONS, crc},
    synth::{self, Synthesis, clip, mul},
    tables::*,
};
use crate::{bits::Bits, demux::number};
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
        let (drc, time, aux) = (b.flag()?, b.flag()?, b.flag()?);
        b.skip(1)?;
        let kind = b.get(3)?;
        let extension = b.flag()?.then_some(kind);
        let checks = b.flag()?;
        let low = b.get(2)?;
        let history = b.flag()?;
        if crc {
            b.skip(16)?
        }
        let perfect = b.flag()?;
        b.skip(6)?;
        let depth = b.get(3)?;
        let differences = [b.flag()?, b.flag()?];
        // Dialogue normalisation is left to the listener.
        b.skip(4)?;
        (low < 3 && !matches!(depth, 4 | 7)).then_some(Self {
            crc,
            blocks,
            size,
            mode,
            rate,
            lossless: pace == 31,
            drc,
            time,
            aux,
            extension,
            checks,
            low,
            history,
            perfect,
            es: depth & 1 != 0,
            depth: [16, 16, 20, 20, 0, 24, 24, 0][depth],
            differences,
        })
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
fn restore(x: &[i32; 8], step: i32, scale: i32, add: bool, out: &mut [i32]) {
    let mut factor = step as i64 * scale as i64;
    let extra = if factor > 1 << 23 {
        (factor >> 23).ilog2() + 1
    } else {
        0
    };
    factor >>= extra;
    for (out, &x) in out.iter_mut().zip(x) {
        let v = clip(synth::round(x as i64 * factor, 22u32.saturating_sub(extra)));
        *out = if add { *out + v } else { v }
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
    fn finish(&mut self, list: &[Channel], base: usize, from: usize, at: usize, n: usize) {
        for (i, ch) in list.iter().enumerate().skip(base) {
            for k in from..ch.bands {
                if let Some(p) = ch.predictors[k] {
                    predict(p, &mut self.band(i, k)[at..at + PAST + n])
                }
            }
        }
        for (i, ch) in list.iter().enumerate().skip(base) {
            let Some(source) = ch.source.checked_sub(1) else {
                continue;
            };
            for k in ch.bands..list[source].bands {
                for j in at..at + n {
                    let v = clip(mul(self.value(source, k, j), ch.joint[k], 17));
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
impl Core {
    /// Forget what a damaged frame has left.
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    /// Read the core itself. The extensions follow by `extend`.
    pub fn read(&mut self, data: &[u8]) -> Option<()> {
        let mut b = Bits::new(data);
        let header = Header::read(&mut b)?;
        self.more = None;
        self.rear = false;
        self.xbr = false;
        self.found = None;
        self.active = 0;
        if !header.history {
            self.field.forget();
            if let Some(f) = &mut self.high {
                f.forget()
            }
        }
        self.header = Some(header);
        self.channels.clear();
        self.frame(&mut b, Part::Core)?;
        self.own = self.channels.len();
        let h = self.header.as_ref()?;
        if h.time {
            b.skip(32)?
        }
        // Only the end of the core is certain when the rest is damaged.
        if h.aux {
            let _ = auxiliary(&mut b);
        }
        if let Some(kind) = h.extension {
            self.found = search(kind, data, h.size, b.pos / 32)
        }
        Some(())
    }
    fn set(&mut self, b: &mut Bits, part: Part) -> Option<usize> {
        let h = self.header.as_ref()?;
        let base = self.channels.len();
        let start = b.pos;
        let mut end = None;
        let count = match part {
            Part::Core => {
                self.subframes = b.get(4)? + 1;
                let n = b.get(3)? + 1;
                if n != LAYOUTS[h.mode].len() {
                    return None;
                }
                n
            }
            Part::Rear => 1,
            Part::More => {
                let more = self.more.as_mut()?;
                end = Some(start + 8 * (b.get(7)? + 1));
                // The caller has put the flag for checks in place of a gain.
                if more.gain != 0 {
                    b.intact(start, end?)?
                }
                let n = b.get(3)? + 1;
                if base + n > CHANNELS {
                    return None;
                }
                more.read(b, n)?;
                n
            }
        };
        self.channels.resize(base + count, Channel::default());
        let list = &mut self.channels[base..];
        for ch in list.iter_mut() {
            ch.bands = b.get(5).filter(|&v| v <= 30)? + 2
        }
        for ch in list.iter_mut() {
            ch.shapes = b.get(5)? + 1
        }
        for ch in list.iter_mut() {
            let mut n = b.get(3)?;
            // Extension sets count from the last channel before them.
            if n > 0 && part == Part::More {
                n += base - 1
            }
            ch.source = Some(n).filter(|&n| n <= base + count)?
        }
        for ch in list.iter_mut() {
            ch.transients = b.get(2)?
        }
        for ch in list.iter_mut() {
            ch.scale_book = b.get(3).filter(|&v| v < 7)?
        }
        for ch in list.iter_mut() {
            ch.allocation_book = b.get(3).filter(|&v| v < 7)?
        }
        for k in 0..10 {
            for ch in list.iter_mut() {
                ch.books[k] = b.get(width(k))?
            }
        }
        for k in 0..10 {
            for ch in list.iter_mut().filter(|c| c.books[k] < SELECTIONS[k]) {
                ch.adjust[k] = ADJUST[b.get(2)?]
            }
        }
        match end {
            Some(end) => b.seek(end)?,
            None if h.crc => b.skip(16)?,
            None => (),
        }
        Some(base)
    }
    /// All subframes of a set of channels.
    fn frame(&mut self, b: &mut Bits, part: Part) -> Option<()> {
        let base = self.set(b, part)?;
        let mut at = 0;
        let mut low = 8;
        for i in 0..self.subframes {
            self.side(b, i, base, part)?;
            self.audio(b, i, base, part, &mut at, &mut low)?
        }
        let blocks = self.header.as_ref()?.blocks;
        self.field.settle(&self.channels, base, 0, blocks);
        Some(())
    }
    /// Parameters of a subframe.
    fn side(&mut self, b: &mut Bits, i: usize, base: usize, part: Part) -> Option<()> {
        let h = self.header.as_ref()?;
        if part == Part::Core {
            self.parts[i] = b.get(2)? + 1;
            b.skip(3)?
        }
        let list = &mut self.channels;
        predictors(b, &mut list[base..], 0)?;
        for ch in &mut list[base..] {
            for k in 0..ch.shapes {
                let v = if ch.allocation_book < 5 {
                    b.prefix(bits::allocations(ch.allocation_book))?
                } else {
                    b.number(ch.allocation_book - 1)?
                };
                ch.quantizers[k] = u8::try_from(v).ok().filter(|&v| v <= 26)?
            }
        }
        for (n, ch) in list.iter().enumerate().skip(base) {
            let list = &mut self.transients[i][n];
            list.fill(0);
            if self.parts[i] > 1 {
                for k in (0..ch.shapes).filter(|&k| ch.quantizers[k] > 0) {
                    list[k] = b.prefix(bits::transients(ch.transients))? as u8
                }
            }
        }
        for (n, ch) in list.iter_mut().enumerate().skip(base) {
            let mut index = 0;
            for k in 0..ch.shapes.max(ch.bands) {
                let quiet = k < ch.shapes && ch.quantizers[k] == 0;
                ch.scales[k] = if quiet {
                    [0; 2]
                } else {
                    let first = scale(b, ch.scale_book, &mut index)?;
                    let split = k < ch.shapes && self.transients[i][n][k] > 0;
                    let second = if split {
                        scale(b, ch.scale_book, &mut index)?
                    } else {
                        first
                    };
                    [first, second]
                }
            }
        }
        ratios(b, list, base)?;
        if h.drc && part == Part::Core {
            b.skip(8)?
        }
        if h.crc {
            b.skip(16)?
        }
        Some(())
    }
    fn audio(
        &mut self,
        b: &mut Bits,
        i: usize,
        base: usize,
        part: Part,
        at: &mut usize,
        low: &mut usize,
    ) -> Option<()> {
        let h = self.header.as_ref()?;
        let n = self.parts[i] * 8;
        if *at + n > h.blocks {
            return None;
        }
        let list = &self.channels;
        for (c, ch) in list.iter().enumerate().skip(base) {
            for k in ch.shapes..ch.bands {
                let out = &mut self.field.band(c, k)[PAST + *at..][..n];
                shape(b, ch.scales[k][0], out)?
            }
        }
        if h.low > 0 && part == Part::Core {
            let n = 2 * h.low * self.parts[i];
            let out = self.low.get_mut(*low..*low + n)?;
            for v in &mut *out {
                *v = b.signed(8)?
            }
            let scale = mul(4697620, *FINE_SCALES.get(b.get(8)?)?, 23);
            for v in out {
                *v = clip((*v * scale) >> 4)
            }
            *low += n
        }
        let steps = if h.lossless {
            &FINE_STEPS
        } else {
            &LOSSY_STEPS
        };
        let mut x = [0; 8];
        for p in 0..self.parts[i] {
            let from = PAST + *at + p * 8;
            for (c, ch) in list.iter().enumerate().skip(base) {
                for k in 0..ch.shapes {
                    let q = ch.quantizers[k] as usize;
                    let out = &mut self.field.band(c, k)[from..from + 8];
                    if q == 0 {
                        out.fill(0);
                        continue;
                    }
                    let coded = samples(b, q, &ch.books, &mut x)?;
                    let change = self.transients[i][c][k] as usize;
                    let mut scale = ch.scales[k][usize::from(change > 0 && p >= change)];
                    if coded {
                        scale = clip(((ch.adjust[q - 1] * scale as i64) >> 22) as i32)
                    }
                    restore(&x, steps[q], scale, false, out)
                }
            }
            if (h.checks || p + 1 == self.parts[i]) && b.get(16)? != 0xffff {
                return None;
            }
        }
        self.field.finish(list, base, 0, *at, n);
        *at += n;
        Some(())
    }
    /// Decode the extensions that are within the core or were found next to
    /// it. A damaged one leaves the core as it was.
    pub fn extend(
        &mut self,
        data: &[u8],
        more: Option<&[u8]>,
        bits: Option<&[u8]>,
        bands: Option<Option<&[u8]>>,
    ) {
        let (kind, at) = self.found.unwrap_or((usize::MAX, 0));
        let size = self.header.as_ref().map_or(0, |h| h.size);
        let own = &data[..data.len().min(size)];
        let good = match more {
            Some(b) => self.more(&mut Bits::new(b)).is_some(),
            None if kind == 6 => {
                let mut b = Bits::new(own);
                b.seek(at).and_then(|_| self.more(&mut b)).is_some()
            }
            None if kind == 0 => {
                let mut b = Bits::new(own);
                self.rear = self
                    .header
                    .as_ref()
                    .is_some_and(|h| h.mask() >> CS & 1 == 0);
                self.rear
                    && b.seek(at)
                        .and_then(|_| self.frame(&mut b, Part::Rear))
                        .is_some()
            }
            None => true,
        };
        if !good {
            self.channels.truncate(self.own);
            self.more = None;
            self.rear = false
        }
        if let Some(b) = bits {
            self.xbr = self.refine(&mut Bits::new(b)).is_some()
        }
        let Some(bands) = bands else {
            return;
        };
        let good = match bands {
            Some(b) => self.widen_sets(&mut Bits::new(b)),
            None if kind == 2 => {
                let mut b = Bits::new(own);
                b.seek(at).and_then(|_| self.widen(&mut b))
            }
            None => return,
        };
        if good.is_none() {
            self.active = 0;
            self.high = None
        }
    }
    fn more(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        if b.get(32)? != 0x47004a03 {
            return None;
        }
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let checked = b.flag()?;
        let width = b.get(5)? + 1;
        if width <= CS as usize || b.get(2)? != 0 {
            return None;
        }
        b.skip(14)?;
        let core = b.get(width)? as u32;
        // Side channels of the core may have moved.
        let mut mask = self.header.as_ref()?.mask();
        for (from, to) in [(LS, LSS), (RS, RSS)] {
            if mask >> from & 1 != 0 && core >> to & 1 != 0 {
                mask ^= 1 << from | 1 << to
            }
        }
        if core != mask {
            return None;
        }
        b.seek(head)?;
        self.more = Some(More {
            width,
            core,
            gain: checked as i32,
            ..More::default()
        });
        self.frame(b, Part::More)
    }
    /// Residual samples of more channels at a higher bit rate.
    fn refine(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        if b.get(32)? != 0x655e315e {
            return None;
        }
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let count = b.get(2)? + 1;
        let mut sizes = [0; 4];
        for v in &mut sizes[..count] {
            *v = b.get(14)? + 1
        }
        let split = b.flag()?;
        let mut sets: Vec<Vec<usize>> = vec![];
        for _ in 0..count {
            let n = b.get(3)? + 1;
            let width = b.get(2)? + 5;
            let bands = (0..n).map(|_| b.get(width).map(|v| v + 1).filter(|&v| v <= BANDS));
            sets.push(bands.collect::<Option<_>>()?)
        }
        b.seek(head)?;
        let mut base = 0;
        for (set, size) in sets.iter().zip(sizes) {
            let end = b.pos + 8 * size;
            if base + set.len() <= self.channels.len() {
                let mut at = 0;
                for i in 0..self.subframes {
                    self.residual(b, i, base, set, split, &mut at)?
                }
            }
            base += set.len();
            b.seek(end)?
        }
        Some(())
    }
    fn residual(
        &mut self,
        b: &mut Bits,
        i: usize,
        base: usize,
        set: &[usize],
        split: bool,
        at: &mut usize,
    ) -> Option<()> {
        let h = self.header.as_ref()?;
        let mut widths = [0; 8];
        let mut quantizers = [[0; BANDS]; 8];
        let mut scales = [[[0; 2]; BANDS]; 8];
        for w in &mut widths[..set.len()] {
            *w = b.get(2)? + 2
        }
        for (k, &n) in set.iter().enumerate() {
            for q in &mut quantizers[k][..n] {
                *q = b.get(widths[k]).filter(|&v| v <= 26)?
            }
        }
        for w in &mut widths[..set.len()] {
            *w = b.get(3).filter(|&v| v > 0)?
        }
        let change = |c: usize, k: usize| match split {
            true => self.transients[i][base + c][k] as usize,
            false => 0,
        };
        for (c, &n) in set.iter().enumerate() {
            let table: &[i32] = if self.channels[base + c].scale_book > 5 {
                &FINE_SCALES
            } else {
                &SCALES
            };
            for k in (0..n).filter(|&k| quantizers[c][k] > 0) {
                let first = *table.get(b.get(widths[c])?)?;
                let second = match change(c, k) {
                    0 => first,
                    _ => *table.get(b.get(widths[c])?)?,
                };
                scales[c][k] = [first, second]
            }
        }
        let mut x = [0; 8];
        for p in 0..self.parts[i] {
            for (c, &n) in set.iter().enumerate() {
                for k in 0..n {
                    let q = quantizers[c][k];
                    if q == 0 {
                        continue;
                    }
                    // No prefix codes here.
                    samples(b, q, &[usize::MAX; 10], &mut x)?;
                    let change = change(c, k);
                    let scale = scales[c][k][usize::from(change > 0 && p >= change)];
                    let out = &mut self.field.band(base + c, k)[PAST + *at + p * 8..][..8];
                    restore(&x, FINE_STEPS[q], scale, true, out)
                }
            }
            if (h.checks || p + 1 == self.parts[i]) && b.get(16)? != 0xffff {
                return None;
            }
        }
        *at += self.parts[i] * 8;
        Some(())
    }
    /// Bands above those of the core from the extension within it.
    fn widen(&mut self, b: &mut Bits) -> Option<()> {
        let revision = b.get(4).filter(|v| (1..=8).contains(v))?;
        self.high_channels.clear();
        self.wide(b, revision, None, self.channels.len())?;
        self.active = self.high_channels.len();
        Some(())
    }
    /// The same from the extension substream.
    fn widen_sets(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        if b.get(32)? != 0x1d95f262 {
            return None;
        }
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let revision = b.get(4).filter(|v| (1..=8).contains(v))?;
        let checked = b.flag()?;
        let count = b.get(2)? + 1;
        let mut sizes = [0; 4];
        let mut channels = [0; 4];
        for v in &mut sizes[..count] {
            *v = b.get(12)? + 1
        }
        for v in &mut channels[..count] {
            *v = b.get(3)? + 1
        }
        b.seek(head)?;
        self.high_channels.clear();
        for (n, size) in channels.into_iter().zip(sizes).take(count) {
            let end = b.pos + 8 * size;
            if self.high_channels.len() + n > self.channels.len() {
                break;
            }
            self.wide(b, revision, Some(checked), n)?;
            b.seek(end)?
        }
        self.active = self.high_channels.len();
        Some(())
    }
    fn wide(&mut self, b: &mut Bits, revision: usize, set: Option<bool>, n: usize) -> Option<()> {
        let h = self.header.as_ref()?;
        let base = self.high_channels.len();
        let start = b.pos;
        let mut end = None;
        if let Some(checked) = set {
            end = Some(start + 8 * (b.get(7)? + 1));
            if checked {
                b.intact(start, end?)?
            }
        }
        let fine = b.flag()?;
        let from = if revision < 8 {
            b.get(5).filter(|&v| v <= 27)?
        } else {
            32
        };
        self.high_channels.resize(base + n, Channel::default());
        let list = &mut self.high_channels[base..];
        for ch in list.iter_mut() {
            ch.bands = b.get(6).filter(|&v| v >= 31)? + 1
        }
        for ch in list.iter_mut() {
            let mut v = b.get(3)?;
            if v > 0 && base > 0 {
                v += base - 1
            }
            ch.source = Some(v).filter(|&v| v <= base + n)?
        }
        for ch in list.iter_mut() {
            ch.scale_book = b.get(3).filter(|&v| v < 6)?
        }
        for ch in list.iter_mut() {
            ch.allocation_book = b.get(3)?
        }
        for k in 0..if fine { 10 } else { 6 } {
            for ch in list.iter_mut() {
                ch.books[k] = b.get(width(k))?
            }
        }
        match end {
            Some(end) => b.seek(end)?,
            None if h.crc => b.skip(16)?,
            None => (),
        }
        let field = self.high.get_or_insert_with(|| Field::new(64));
        let steps = if h.lossless {
            &FINE_STEPS
        } else {
            &LOSSY_STEPS
        };
        let mut at = 0;
        for i in 0..self.subframes {
            let list = &mut self.high_channels;
            predictors(b, &mut list[base..], from)?;
            for ch in &mut list[base..] {
                let mut v = 0;
                for k in from..ch.bands {
                    if ch.allocation_book < 7 {
                        let size = if fine { 7 } else { 5 };
                        v += b.prefix(bits::samples(size, ch.allocation_book))?
                    } else {
                        v = b.number(if fine { 4 } else { 3 })?
                    }
                    let most = if fine { 15 } else { 7 };
                    ch.quantizers[k] = u8::try_from(v).ok().filter(|&v| v <= most)?
                }
            }
            for ch in &mut list[base..] {
                let mut index = 0;
                for k in from..ch.bands {
                    ch.scales[k][0] = scale(b, ch.scale_book, &mut index)?
                }
            }
            ratios(b, list, base)?;
            if h.crc {
                b.skip(16)?
            }
            let parts = self.parts[i];
            let n = parts * 8;
            for (c, ch) in list.iter().enumerate().skip(base) {
                for k in from..ch.bands {
                    let out = &mut field.band(c, k)[PAST + at..][..n];
                    let scale = ch.scales[k][0];
                    match ch.quantizers[k] {
                        // Noise in place of an empty band.
                        0 if scale > 1 => {
                            for v in out {
                                self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
                                let noise = (self.seed & 0x7fffffff) as i32 - 0x40000000;
                                *v = mul(noise, scale, 31)
                            }
                        }
                        0 => out.fill(0),
                        1 => {
                            for out in out.chunks_mut(16) {
                                shape(b, scale, out)?
                            }
                        }
                        _ => (),
                    }
                }
            }
            let mut x = [0; 8];
            for p in 0..parts {
                for (c, ch) in list.iter().enumerate().skip(base) {
                    for k in from..ch.bands {
                        let q = ch.quantizers[k] as usize;
                        if q > 1 {
                            samples(b, q - 1, &ch.books, &mut x)?;
                            let out = &mut field.band(c, k)[PAST + at + p * 8..][..8];
                            restore(&x, steps[q - 1], ch.scales[k][0], false, out)
                        }
                    }
                }
                if (h.checks || p + 1 == parts) && b.get(16)? != 0xffff {
                    return None;
                }
            }
            field.finish(list, base, from, at, n);
            at += n
        }
        field.settle(&self.high_channels, base, from, h.blocks);
        Some(())
    }
    /// Speaker of a coded channel.
    fn speaker(&self, i: usize) -> Option<u8> {
        let mode = self.header.as_ref()?.mode;
        if let Some(&s) = LAYOUTS[mode].get(i) {
            return Some(match (&self.more, s) {
                (Some(m), LS) if m.core >> LS & 1 == 0 => LSS,
                (Some(m), RS) if m.core >> RS & 1 == 0 => RSS,
                _ => s,
            });
        }
        match &self.more {
            Some(m) => (0..32).filter(|&s| m.mask >> s & 1 != 0).nth(i - self.own),
            None => Some(CS),
        }
    }
    /// Run the filter banks. With `double` the output has twice the rate even
    /// without the extension for it. `bounded` keeps to 24 bits.
    pub fn filter(&mut self, double: bool, bounded: bool) -> Option<Sound> {
        let h = self.header.as_ref()?;
        let wide = double || self.active > 0;
        if wide != self.doubled {
            self.synthesis.fill(Synthesis::default());
            self.last = 0;
            self.doubled = wide
        }
        let unit = if wide { 64 } else { 32 };
        let t = &*TABLES;
        let mut channels = vec![];
        for i in 0..self.channels.len() {
            let mut out = vec![0; h.blocks * unit];
            for (n, out) in out.chunks_exact_mut(unit).enumerate() {
                let core = |k| self.field.value(i, k, n);
                let state = &mut self.synthesis[i];
                if !wide {
                    let x: [i32; 32] = std::array::from_fn(core);
                    let window = if h.perfect { &t.exact } else { &t.smooth };
                    state.step(window, &x, out, bounded);
                    continue;
                }
                let high = self.high.as_ref().filter(|_| i < self.active && !double);
                let x: [i32; 64] = std::array::from_fn(|k| {
                    let v = if k < 32 { core(k) } else { 0 };
                    v + high.map_or(0, |f| f.value(i, k, n))
                });
                state.step(&t.wide, &x, out, bounded)
            }
            channels.push((self.speaker(i)?, out))
        }
        if h.low > 0 {
            let mut out = vec![0; h.blocks * 32];
            synth::low(&self.low, h.low == 1, &mut out);
            if wide {
                let mut more = vec![0; h.blocks * 64];
                synth::double(&out, &mut self.last, &mut more);
                out = more
            }
            let n = h.blocks * h.low / 4;
            self.low.copy_within(n..n + 8, 0);
            channels.push((LFE, out))
        }
        let rate = h.rate << wide as u32;
        Some(Sound { rate, channels })
    }
    /// Take the channels of the extensions out of those of the core.
    pub fn separate(&self, sound: &mut Sound) -> Option<()> {
        let h = self.header.as_ref()?;
        if self.rear && h.es && h.mode >= 8 {
            for side in [LS, RS] {
                sound.pair(side, CS, |v, c| *v = v.wrapping_sub(mul(*c, 5931520, 23)))
            }
        }
        if let Some(m) = self.more.as_ref().filter(|m| m.gain != 0) {
            for (_, out) in sound.channels.iter_mut().filter(|c| m.core >> c.0 & 1 != 0) {
                for v in out {
                    *v = mul(*v, m.gain, 16)
                }
            }
            for &(channel, speaker, c) in &m.mix {
                let from = self.speaker(self.own + channel)?;
                let c = mul(c, m.gain, 16);
                sound.pair(speaker, from, |v, x| *v = v.wrapping_sub(mul(*x, c, 15)))
            }
        }
        if !self.rear && self.more.is_none() {
            let swap = |a: &mut i32, b: &mut i32| {
                (*a, *b) = (a.wrapping_add(*b), a.wrapping_sub(*b));
            };
            if h.mode == 3 || h.differences[0] && h.mode > 0 {
                sound.pair(L, R, swap)
            }
            if h.differences[1] && h.mode >= 8 {
                sound.pair(LS, RS, swap)
            }
        }
        Some(())
    }
    /// Names of the extensions in use.
    pub fn extensions(&self) -> (bool, bool) {
        (self.rear || self.more.is_some(), self.active > 0)
    }
}
fn width(quantizer: usize) -> usize {
    [1, 2, 2, 2, 2, 3, 3, 3, 3, 3][quantizer]
}
impl More {
    fn read(&mut self, b: &mut Bits, channels: usize) -> Option<()> {
        self.gain = 0;
        self.mask = (b.get(self.width - CS as usize)? as u32) << CS;
        if self.mask.count_ones() as usize != channels || self.mask & self.core != 0 {
            return None;
        }
        if !b.flag()? {
            return Some(());
        }
        let embedded = b.flag()?;
        // Steps of two decibels start at -60 dB.
        let gain = *UNMIX.get((b.get(6)? * 4).checked_sub(44)?)?;
        let mut masks = [0; CHANNELS];
        for m in &mut masks[..channels] {
            *m = b.get(self.width)? as u32;
            if *m & !self.core != 0 {
                return None;
            }
        }
        for (i, m) in masks[..channels].iter().enumerate() {
            for s in (0..32).filter(|s| m >> s & 1 != 0) {
                let code = b.get(7)?;
                let v = match code & 63 {
                    0 => 0,
                    n => *MIX.get(n * 4 - 3)?,
                };
                self.mix.push((i, s, if code >> 6 != 0 { v } else { -v }))
            }
        }
        if embedded {
            self.gain = gain
        }
        Some(())
    }
}
/// Pass over the block with a downmix, which nothing here asks for.
fn auxiliary(b: &mut Bits) -> Option<()> {
    let start = b.pos;
    let mut run = || {
        b.skip(6)?;
        b.align(32)?;
        (b.get(32)? == 0x9a1105a0).then_some(())?;
        if b.flag()? {
            b.skip(47)?
        }
        Some(())
    };
    let good = run();
    if good.is_none() {
        b.pos = start
    }
    good
}
/// An extension within the core begins with a mark and tells its size. The
/// search starts at the end because samples may look like a mark.
fn search(kind: usize, data: &[u8], size: usize, from: usize) -> Option<(usize, usize)> {
    let word = |i: usize| data.get(4 * i..4 * i + 4).map(|b| number(b) as usize);
    let end = size.min(data.len()) / 4;
    (from..end).rev().find_map(|i| {
        let next = word(i + 1)?;
        let left = size - 4 * i;
        let at = match (kind, word(i)?) {
            (0, 0x5a5a5a5a) => {
                let n = (next >> 22) + 1;
                let sane = n >= 96 && (n == left || n == left + 1) && next >> 15 & 0x7f == 8;
                sane.then_some(49)?
            }
            (2, 0x1d95f262) => {
                let n = (next >> 20) + 1;
                (n >= 96 && n == left).then_some(44)?
            }
            (6, 0x47004a03) => {
                let n = (next >> 26) + 1;
                let head = data.get(4 * i + 4..4 * i + n)?;
                (n >= 11 && crc(head) == 0).then_some(0)?
            }
            _ => return None,
        };
        Some((kind, 32 * i + at))
    })
}
