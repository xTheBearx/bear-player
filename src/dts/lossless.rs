// The lossless extension of DTS-HD Master Audio. Channel sets hold one or two
// frequency bands of predicted samples in Rice codes, on their own or as the
// difference to what the core decodes to.
use super::{
    core::{L, R, Sound},
    substream::RATES,
    synth::{clip, mul, round},
    tables::{BANDS, MIX, REFLECTIONS, UNMIX},
};
use crate::bits::Bits;
const SETS: usize = 3;
const CHANNELS: usize = 8;
/// Samples of the lower band before the frame which join the bands.
const PAST: usize = 8;
/// Space for data that arrives ahead of its time.
const BUFFER: usize = 240 << 10;
#[derive(Default)]
struct Band {
    /// Pairs share content, and their channels have another order.
    pairs: Option<([usize; CHANNELS], [i32; CHANNELS / 2])>,
    /// Coefficients of adaptive predictors, else orders of fixed ones.
    adaptive: [Vec<i32>; CHANNELS],
    fixed: [usize; CHANNELS],
    mixed: bool,
    /// Bytes of the low bits in every segment.
    low_size: usize,
    low_bits: [usize; CHANNELS],
    dropped: [usize; CHANNELS],
    samples: Vec<Vec<i32>>,
    low: Vec<Vec<i32>>,
}
/// Coefficients of a downmix that lies in the sets before this one.
#[derive(Default)]
struct Downmix {
    /// Per channel of the earlier sets: gain, reciprocal and the coefficients
    /// of the channels of this set.
    rows: Vec<(i32, i32, Vec<i32>)>,
}
#[derive(Default)]
struct Set {
    channels: usize,
    /// Channels that do not need the core.
    whole: usize,
    depth: usize,
    storage: usize,
    rate: u32,
    primary: bool,
    embedded: bool,
    layered: bool,
    mix: Downmix,
    /// Channels of the layers below.
    below: usize,
    speakers: Vec<u8>,
    bands: Vec<Band>,
    /// Bits of a coding parameter.
    width: usize,
    past: Vec<[i32; PAST]>,
    coding: Coding,
}
/// Parameters of the current segment by channel, or one for all of them.
#[derive(Default)]
struct Coding {
    common: bool,
    rice: [bool; CHANNELS],
    /// Bits of isolated large samples, or zero.
    outliers: [usize; CHANNELS],
    first: [(usize, usize); CHANNELS],
    rest: [usize; CHANNELS],
}
#[derive(Default)]
struct Frame {
    size: usize,
    sets: usize,
    segments: usize,
    /// Logarithm and number of samples of a segment.
    log: usize,
    unit: usize,
    size_bits: usize,
    checks: usize,
    split: bool,
    mask_bits: usize,
    low_bits: usize,
}
#[derive(Default)]
pub struct Lossless {
    frame: Frame,
    sets: Vec<Set>,
    buffer: Vec<u8>,
    wait: usize,
    stream: usize,
}
pub enum Failure {
    /// The data only starts in this or a later packet.
    Late,
    Damaged,
}
/// Place of the samples of a frame within a packet of the substream.
pub struct Source<'a> {
    pub data: &'a [u8],
    pub sync: Option<(usize, usize)>,
    pub stream: usize,
    /// Channels name their loudspeakers.
    pub placed: bool,
}
impl Lossless {
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.wait = 0
    }
    pub fn rate(&self) -> u32 {
        self.sets.first().map_or(0, |s| s.rate)
    }
    /// Whether samples depend on the core, and on that of the frame before.
    pub fn dependent(&self) -> bool {
        self.sets.iter().any(|s| s.whole + 1 != 1 << s.channels)
    }
    pub fn layers(&self) -> usize {
        self.sets.len()
    }
    /// Read the packet of a frame. The encoder may have sent parts of it with
    /// earlier packets to smooth the data rate.
    pub fn read(&mut self, s: &Source) -> Result<(), Failure> {
        if self.stream != s.stream {
            self.clear();
            self.stream = s.stream
        }
        if self.buffer.is_empty() {
            return self.direct(s);
        }
        if s.data.len() > BUFFER - self.buffer.len().min(BUFFER) {
            self.clear();
            return Err(Failure::Damaged);
        }
        self.buffer.extend_from_slice(s.data);
        if self.wait > 1 {
            self.wait -= 1;
            return Err(Failure::Late);
        }
        self.wait = 0;
        let buffer = std::mem::take(&mut self.buffer);
        self.parse(&buffer, s.placed)?;
        self.buffer = buffer
            .get(self.frame.size..)
            .ok_or(Failure::Damaged)?
            .to_vec();
        Ok(())
    }
    fn direct(&mut self, s: &Source) -> Result<(), Failure> {
        let mut data = s.data;
        match self.parse(data, s.placed) {
            Err(Failure::Late) => {
                // A jump has landed within a smoothed part.
                let (at, wait) = s.sync.ok_or(Failure::Late)?;
                data = data
                    .get(at..)
                    .filter(|d| !d.is_empty())
                    .ok_or(Failure::Late)?;
                if wait > 0 {
                    self.buffer = data[..data.len().min(BUFFER)].to_vec();
                    self.wait = wait;
                    return Err(Failure::Late);
                }
                self.parse(data, s.placed)?
            }
            r => r?,
        }
        let rest = data.get(self.frame.size..).ok_or(Failure::Damaged)?;
        if rest.len() <= BUFFER {
            self.buffer = rest.to_vec()
        }
        Ok(())
    }
    fn parse(&mut self, data: &[u8], placed: bool) -> Result<(), Failure> {
        let mut b = Bits::new(data);
        if b.get(32) != Some(0x41a29547) {
            return Err(Failure::Late);
        }
        self.sets.clear();
        let done = self.contents(&mut b, placed);
        if done.is_none() {
            self.sets.clear()
        }
        done.ok_or(Failure::Damaged)
    }
    fn contents(&mut self, b: &mut Bits, placed: bool) -> Option<()> {
        self.frame = Frame::read(b)?;
        let f = &self.frame;
        let mut below = 0;
        for i in 0..f.sets {
            let s = Set::read(b, f, i == 0, below, placed)?;
            if let Some(p) = self.sets.first() {
                let same = |s: &Set| (s.bands.len(), s.rate, s.depth, s.storage);
                (same(p) == same(&s)).then_some(())?
            }
            if s.layered {
                below += s.channels
            }
            self.sets.push(s)
        }
        // Each layer also scales those below it.
        for i in (1..f.sets).rev() {
            let (a, b) = self.sets.split_at_mut(i + 1);
            if a[i].inside()
                && let Some(next) = b.iter().find(|s| s.inside())
            {
                a[i].rescale(next)?
            }
        }
        self.segments(b)
    }
    /// Sizes of all segments, then their data.
    fn segments(&mut self, b: &mut Bits) -> Option<()> {
        let f = &self.frame;
        let bands = self.sets.first()?.bands.len();
        let count = bands * f.segments * f.sets;
        if count > 1024 {
            return None;
        }
        let start = b.pos;
        let sizes: Vec<_> = (0..count)
            .map(|_| b.get(f.size_bits).filter(|&n| n < f.size))
            .collect::<Option<_>>()?;
        b.align(8)?;
        b.skip(16)?;
        b.intact(start, b.pos)?;
        for s in &mut self.sets {
            for band in &mut s.bands {
                band.samples = vec![vec![0; f.unit * f.segments]; s.channels];
                if band.low_size > 0 {
                    band.low = band.samples.clone()
                }
            }
        }
        let mut sizes = sizes.into_iter();
        for band in 0..bands {
            for segment in 0..f.segments {
                for s in &mut self.sets {
                    let end = b.pos + 8 * (sizes.next()? + 1);
                    if end > b.end {
                        return None;
                    }
                    if s.segment(b, f, band, segment, end).is_none() {
                        s.silence(band, segment * f.unit..(segment + 1) * f.unit)
                    }
                    b.seek(end)?
                }
            }
        }
        Some(())
    }
    /// Combine everything into samples of `format` bits by loudspeaker. With
    /// `skip` only the core shows, as after a jump where it has no history.
    pub fn finish(&mut self, core: Option<&Sound>, skip: bool) -> Option<Sound> {
        let count = self.sets.len();
        if skip {
            let n = self.frame.unit * self.frame.segments;
            for s in &mut self.sets {
                for band in 0..s.bands.len() {
                    // Those of the previous frame are gone.
                    s.bands[band].samples = vec![vec![0; n]; s.channels];
                    s.silence(band, 0..n);
                    s.bands[band].low_bits = [0; CHANNELS];
                    s.bands[band].dropped = [0; CHANNELS]
                }
                for (i, &speaker) in s.speakers.iter().enumerate() {
                    if core.is_some_and(|c| c.alias(speaker).is_some()) {
                        s.whole &= !(1 << i)
                    }
                }
                s.embedded &= s.primary
            }
            self.frame.split = false;
            self.frame.low_bits = 0
        }
        let f = &self.frame;
        for i in 0..count {
            let (s, above) = self.sets.split_at_mut(i + 1);
            let s = &mut s[i];
            s.bands[0].predict();
            if s.whole + 1 != 1 << s.channels {
                let above = above.iter().find(|n| s.layered && n.inside());
                s.correct(core?, above, f)?
            }
            if f.split {
                s.bands[0].assemble(f.low_bits)
            }
            for band in s.bands.iter_mut().skip(1) {
                band.predict();
                band.assemble(f.low_bits)
            }
        }
        for i in 1..count {
            let (below, s) = self.sets.split_at_mut(i);
            if s[0].inside() {
                s[0].separate(below)
            }
        }
        let depth = self.sets.first()?.depth;
        let shift = 24 - depth as u32;
        let mut channels = vec![];
        let mut rate = 0;
        for s in &mut self.sets {
            rate = s.rate << (s.bands.len() - 1);
            let list = match s.bands.len() {
                1 => std::mem::take(&mut s.bands[0].samples),
                _ => s.join(),
            };
            for (mut list, &speaker) in list.into_iter().zip(&s.speakers) {
                for v in &mut list {
                    *v = clip(v.wrapping_shl(shift))
                }
                channels.push((speaker, list))
            }
        }
        Some(Sound { rate, channels })
    }
}
mod layout;
impl Set {
    /// Whether the sets below contain a downmix of this one.
    fn inside(&self) -> bool {
        !self.primary && self.embedded && self.layered
    }
    fn rescale(&mut self, next: &Set) -> Option<()> {
        for (i, (gain, inverse, list)) in self.mix.rows.iter_mut().enumerate() {
            let (g, v, _) = next.mix.rows.get(i)?;
            *gain = mul(*gain, *g, 15);
            *inverse = mul(*inverse, *v, 16);
            for (k, c) in list.iter_mut().enumerate() {
                let (g, _, _) = next.mix.rows.get(self.below + k)?;
                *c = mul(mul(*c, *v, 16), *g, 15)
            }
        }
        Some(())
    }
    fn silence(&mut self, band: usize, range: std::ops::Range<usize>) {
        let first = range.start == 0;
        let band_data = &mut self.bands[band];
        for list in band_data.samples.iter_mut().chain(&mut band_data.low) {
            list[range.clone()].fill(0)
        }
        if band > 0 && first {
            self.past.fill([0; PAST])
        }
    }
    fn parameters(&mut self, b: &mut Bits, band: usize, first: bool) -> Option<()> {
        let c = &mut self.coding;
        c.common = b.flag()?;
        let n = if c.common { 1 } else { self.channels };
        for i in 0..n {
            c.rice[i] = b.flag()?;
            c.outliers[i] = 0;
            if !c.common && c.rice[i] && b.flag()? {
                c.outliers[i] = b.get(self.width)? + 1
            }
        }
        let orders = &self.bands[band].adaptive;
        for i in 0..n {
            // One bit would only hold a zero, so linear codes skip that size.
            let mut read = || {
                let v = b.get(self.width)?;
                Some(v + usize::from(!c.rice[i] && v > 0))
            };
            c.first[i] = (0, 0);
            if first {
                let count = if c.common {
                    orders[..self.channels].iter().map(Vec::len).max()?
                } else {
                    orders[i].len()
                };
                c.first[i] = (count, read()?)
            }
            c.rest[i] = read()?
        }
        Some(())
    }
    fn segment(
        &mut self,
        b: &mut Bits,
        f: &Frame,
        band: usize,
        segment: usize,
        end: usize,
    ) -> Option<()> {
        if segment == 0 || !b.flag()? {
            self.parameters(b, band, segment == 0)?
        }
        let c = &self.coding;
        let at = segment * f.unit;
        for (i, list) in self.bands[band].samples.iter_mut().enumerate() {
            let k = if c.common { 0 } else { i };
            let (count, bits) = c.first[k];
            let (first, rest) = list.get_mut(at..at + f.unit)?.split_at_mut_checked(count)?;
            residuals(b, c.rice[k], bits, first)?;
            if c.outliers[k] == 0 {
                residuals(b, c.rice[k], c.rest[k], rest)?;
                continue;
            }
            // Isolated samples are marked by their place.
            rest.fill(0);
            for _ in 0..b.get(f.log)? {
                *rest.get_mut(b.get(f.log)?)? = 1
            }
            for v in rest {
                *v = if *v > 0 {
                    b.folded(c.outliers[k])?
                } else {
                    b.rice(c.rest[k])?
                }
            }
        }
        if segment == 0 && band == 1 {
            let bits = b.get(5)? + 1;
            for list in &mut self.past {
                for v in &mut list[1..] {
                    *v = b.signed(bits)?
                }
            }
        }
        let band = &mut self.bands[band];
        if band.low_size > 0 {
            b.seek(end.checked_sub(8 * band.low_size)?)?;
            for (list, &bits) in band.low.iter_mut().zip(&band.low_bits) {
                if bits > 0 {
                    for v in &mut list[at..at + f.unit] {
                        *v = b.number(bits)?
                    }
                }
            }
        }
        (b.pos <= end).then_some(())
    }
    /// Add the output of the core in the resolution of the residual.
    fn correct(&mut self, core: &Sound, above: Option<&Set>, f: &Frame) -> Option<()> {
        if core.rate != self.rate {
            return None;
        }
        for i in 0..self.channels {
            if self.whole >> i & 1 != 0 {
                continue;
            }
            let from = core.alias(self.speakers[i])?;
            let band = &mut self.bands[0];
            let to = &mut band.samples[i];
            if from.len() != to.len() {
                return None;
            }
            let shift = 24 - self.depth + low_width(band.low_bits[i], band.dropped[i], f.low_bits);
            if shift > 24 {
                return None;
            }
            let half = (1 << shift) >> 1;
            let to = to.iter_mut().zip(from);
            match above {
                Some(s) => {
                    let gain = s.mix.rows.get(self.below + i)?.1;
                    for (to, &v) in to {
                        *to = to.wrapping_add(clip(mul(v, gain, 16).wrapping_add(half) >> shift))
                    }
                }
                None => {
                    for (to, &v) in to {
                        *to = to.wrapping_add((v + half) >> shift)
                    }
                }
            }
        }
        Some(())
    }
    /// Take the channels of this set out of those below.
    fn separate(&self, below: &mut [Set]) {
        let mut rows = self.mix.rows.iter();
        for s in below.iter_mut().filter(|s| s.layered) {
            for i in 0..s.channels {
                let Some((_, _, row)) = rows.next() else {
                    return;
                };
                for (k, &c) in row.iter().enumerate().filter(|c| *c.1 != 0) {
                    let subtract = |to: &mut [i32], from: &[i32]| {
                        for (to, &v) in to.iter_mut().zip(from) {
                            *to = to.wrapping_sub(mul(v, c, 15))
                        }
                    };
                    for (a, b) in s.bands.iter_mut().zip(&self.bands).filter(|b| b.1.mixed) {
                        subtract(&mut a.samples[i], &b.samples[k])
                    }
                    if self.bands.get(1).is_some_and(|b| b.mixed) {
                        subtract(&mut s.past[i], &self.past[k])
                    }
                }
            }
        }
    }
    /// Merge two bands into samples of twice the rate.
    fn join(&mut self) -> Vec<Vec<i32>> {
        let (a, b) = self.bands.split_at_mut(1);
        let bands = a[0].samples.iter().zip(&mut b[0].samples);
        bands
            .zip(&self.past)
            .map(|((low, high), past)| {
                let mut low = [&past[..], low].concat();
                merge(&mut low, high);
                let pairs = high.iter().zip(&low[1..]);
                pairs.flat_map(|(&a, &b)| [a, b]).collect()
            })
            .collect()
    }
}
mod reconstruct;
use reconstruct::{low_width, merge, residuals};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_band_consumes_fixed_orders_low_bits_and_adjustments_in_order() {
        let frame = Frame {
            split: true,
            size_bits: 4,
            size: 9,
            checks: 2,
            unit: 4,
            ..Frame::default()
        };
        let set = Set {
            channels: 2,
            ..Set::default()
        };
        let mut b = Bits::new(&[0x0, 0x31, 0x91, 0x88, 0x0]);
        let band = set.band(&mut b, &frame, 0).unwrap();
        assert_eq!(b.pos, 33);
        assert_eq!(&band.fixed[..2], &[1, 2]);
        assert_eq!(band.low_size, 5);
        assert_eq!(&band.low_bits[..2], &[2, 3]);
        assert_eq!(&band.dropped[..2], &[1, 0]);
        b.pos = 0;
        b.end = 32;
        assert!(set.band(&mut b, &frame, 0).is_none());
    }
}
