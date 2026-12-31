// Parse HEVC sequence parameter sets, including range extensions.
use super::*;
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Delta {
    pub poc: i32,
    pub used: bool,
}
#[derive(Default, Clone)]
pub struct Sequence {
    pub scaling: Option<Box<Scaling>>,
    pub w: usize,
    pub h: usize,
    /// Conformance window: left, top, width and height in luma samples.
    pub window: [usize; 4],
    pub profile: usize,
    pub level: usize,
    pub format: usize,
    pub ctb: usize,
    pub min: usize,
    pub depth: [usize; 2],
    pub bits: usize,
    /// Most pictures in memory at a time.
    pub buffers: usize,
    pub min_t: usize,
    pub max_t: usize,
    /// Maximum transform hierarchy depth for inter and intra blocks.
    pub max_split: [usize; 2],
    pub sao: bool,
    pub amp: bool,
    pub pcm: Option<Pcm>,
    pub temporal: bool,
    pub smoothing: bool,
    pub sets: Vec<Vec<Delta>>,
    pub long: Option<Vec<(i32, bool)>>,
    pub fps: Option<f64>,
    pub signal: Option<crate::color::Signal>,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub range: Range,
}
#[derive(Clone, Copy)]
pub struct Pcm {
    pub depth: [usize; 2],
    pub min: usize,
    pub max: usize,
    pub unfiltered: bool,
}
/// Tools from the range extensions, H.265 7.3.2.2.2.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Range {
    pub rotation: bool,
    pub context: bool,
    pub implicit: bool,
    pub explicit: bool,
    pub extended: bool,
    pub unsmoothed: bool,
    pub offsets: bool,
    pub rice: bool,
    pub align: bool,
}
pub(super) fn short(r: &mut Bits, sets: &[Vec<Delta>], slice: bool) -> Option<Vec<Delta>> {
    let v = if !sets.is_empty() && r.flag()? {
        predicted_deltas(r, sets, slice)?
    } else {
        explicit_deltas(r)?
    };
    (v.len() <= 16).then_some(v)
}
fn predicted_deltas(r: &mut Bits, sets: &[Vec<Delta>], slice: bool) -> Option<Vec<Delta>> {
    let mut v = Vec::new();
    let offset = if slice { r.ue()? } else { 0 };
    let prev = sets.get(sets.len().checked_sub(offset.checked_add(1)?)?)?;
    let sign = if r.flag()? { -1 } else { 1 };
    let size = r.ue()?;
    if size >= 1 << 15 {
        return None;
    }
    let delta = sign * (1 + size as i32);
    let last = Delta {
        poc: 0,
        used: false,
    };
    for d in prev.iter().chain(&[last]) {
        let used = r.flag()?;
        if (used || r.flag()?) && d.poc + delta != 0 {
            v.push(Delta {
                poc: d.poc + delta,
                used,
            })
        }
    }
    v.sort_by_key(|p| (p.poc > 0, p.poc.abs()));
    Some(v)
}
fn explicit_deltas(r: &mut Bits) -> Option<Vec<Delta>> {
    let mut v = Vec::new();
    let neg = r.ue()?;
    let pos = r.ue()?;
    if neg > 16 || pos > 16 || neg + pos > 16 {
        return None;
    }
    for (count, d) in [(neg, -1), (pos, 1)] {
        let mut n = 0;
        for _ in 0..count {
            let step = r.ue()?;
            if step >= 1 << 15 {
                return None;
            }
            n += d * (1 + step as i32);
            v.push(Delta {
                poc: n,
                used: r.flag()?,
            })
        }
    }
    Some(v)
}
// Hypothetical reference decoder timing is only skipped, H.265 E.2.2.
fn hrd(r: &mut Bits, common: bool, layers: usize) -> Option<()> {
    let (mut nal, mut vcl, mut sub) = (false, false, false);
    if common {
        nal = r.flag()?;
        vcl = r.flag()?;
        if nal || vcl {
            sub = r.flag()?;
            if sub {
                r.skip(19)?
            }
            r.skip(8)?;
            if sub {
                r.skip(4)?
            }
            r.skip(15)?
        }
    }
    for _ in 0..=layers {
        hrd_layer(r, nal as usize + vcl as usize, sub)?;
    }
    Some(())
}
fn hrd_layer(r: &mut Bits, streams: usize, sub: bool) -> Option<()> {
    let fixed = r.flag()? || r.flag()?;
    let mut low = false;
    if fixed {
        r.ue()?;
    } else {
        low = r.flag()?
    }
    let count = if low { 1 } else { 1 + r.ue()? };
    if count > 32 {
        return None;
    }
    for _ in 0..streams * count {
        for _ in 0..if sub { 4 } else { 2 } {
            r.ue()?;
        }
        r.skip(1)?
    }
    Some(())
}
impl Sequence {
    pub fn parse(r: &mut Bits) -> Option<(usize, Self)> {
        r.skip(4)?;
        let layers = r.get(3)?;
        r.skip(1)?;
        r.skip(2)?;
        let mut s = Self::profile(r)?;
        Self::skip_sublayers(r, layers)?;
        let id = r.ue()?;
        s.dimensions(r, id)?;
        s.sample_depth(r, layers)?;
        s.block_limits(r)?;
        s.tools(r)?;
        s.reference_sets(r)?;
        s.temporal = r.flag()?;
        s.smoothing = r.flag()?;
        // Damaged usability information does not prevent decoding.
        let vui = r.flag()?;
        if vui && s.usability(r, layers).is_none() {
            return Some((id, s));
        }
        s.extensions(r)?;
        Some((id, s))
    }
    fn profile(r: &mut Bits) -> Option<Self> {
        let mut s = Self {
            profile: {
                r.skip(1)?;
                r.get(5)?
            },
            ..Self::default()
        };
        r.skip(80)?;
        s.level = r.get(8)?;
        Some(s)
    }
    fn skip_sublayers(r: &mut Bits, layers: usize) -> Option<()> {
        let mut flags = vec![];
        for _ in 0..layers {
            flags.push(r.get(2)?)
        }
        if layers != 0 {
            r.skip(2 * (8 - layers))?
        }
        for f in flags {
            if f & 2 != 0 {
                r.skip(88)?
            }
            if f & 1 != 0 {
                r.skip(8)?
            }
        }
        Some(())
    }
    fn dimensions(&mut self, r: &mut Bits, id: usize) -> Option<()> {
        self.format = r.ue()?;
        if id > 15 || self.format > 3 || self.format == 3 && r.flag()? {
            return None;
        }
        self.w = r.ue()?;
        self.h = r.ue()?;
        if self.w == 0 || self.h == 0 || self.w.max(self.h) > 16888 || self.w * self.h > 1 << 26 {
            return None;
        }
        self.window = [0, 0, self.w, self.h];
        if r.flag()? {
            self.crop(r)?;
        }
        Some(())
    }
    fn crop(&mut self, r: &mut Bits) -> Option<()> {
        let (dx, dy) = self.sub();
        let [a, b, c, d] = [r.ue()?, r.ue()?, r.ue()?, r.ue()?];
        if a > self.w || b > self.w || c > self.h || d > self.h {
            return None;
        }
        self.window = [
            a * dx,
            c * dy,
            self.w.checked_sub((a + b) * dx)?,
            self.h.checked_sub((c + d) * dy)?,
        ];
        if self.window[2] == 0 || self.window[3] == 0 {
            return None;
        }
        Some(())
    }
    fn sample_depth(&mut self, r: &mut Bits, layers: usize) -> Option<()> {
        self.depth = [8 + r.ue()?, 8 + r.ue()?];
        self.bits = 4 + r.ue()?;
        if self.depth.iter().any(|&d| d > 16) || self.bits > 16 {
            return None;
        }
        for _ in if r.flag()? { 0 } else { layers }..=layers {
            self.buffers = 1 + r.ue()?;
            r.ue()?;
            r.ue()?;
        }

        Some(())
    }
    fn block_limits(&mut self, r: &mut Bits) -> Option<()> {
        self.min = 3 + r.ue()?;
        self.ctb = self.min.checked_add(r.ue()?)?;
        self.min_t = 2 + r.ue()?;
        self.max_t = self.min_t.checked_add(r.ue()?)?;
        if !(4..=6).contains(&self.ctb)
            || self.min_t >= self.min
            || self.max_t > 5
            || self.max_t > self.ctb
            || !self.w.is_multiple_of(1 << self.min)
            || !self.h.is_multiple_of(1 << self.min)
        {
            return None;
        }
        self.max_split = [r.ue()?, r.ue()?];

        Some(())
    }
    fn tools(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            self.scaling = Some(Box::new(if r.flag()? {
                Scaling::parse(r, self.format)?
            } else {
                Scaling::default()
            }))
        }
        self.amp = r.flag()?;
        self.sao = r.flag()?;
        if r.flag()? {
            let depth = [1 + r.get(4)?, 1 + r.get(4)?];
            let min = 3 + r.ue()?;
            let max = min.checked_add(r.ue()?)?;
            if max > 5 || depth[0] > self.depth[0] || depth[1] > self.depth[1] {
                return None;
            }
            self.pcm = Some(Pcm {
                depth,
                min,
                max,
                unfiltered: r.flag()?,
            })
        }

        Some(())
    }
    fn reference_sets(&mut self, r: &mut Bits) -> Option<()> {
        let count = r.ue()?;
        if count > 64 {
            return None;
        }
        for _ in 0..count {
            self.sets.push(short(r, &self.sets, false)?)
        }
        if r.flag()? {
            let mut list = vec![];
            for _ in 0..r.ue()?.min(33) {
                list.push((r.get(self.bits)? as i32, r.flag()?))
            }
            self.long = Some(list)
        }

        Some(())
    }
    fn extensions(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag().unwrap_or(false) {
            let range = r.flag()?;
            r.skip(2)?;
            // The screen content extension changes the block syntax.
            let screen = r.flag()?;
            r.skip(4)?;
            if range && self.extends() {
                self.range = Range {
                    rotation: r.flag()?,
                    context: r.flag()?,
                    implicit: r.flag()?,
                    explicit: r.flag()?,
                    extended: r.flag()?,
                    unsmoothed: r.flag()?,
                    offsets: r.flag()?,
                    rice: r.flag()?,
                    align: r.flag()?,
                }
            }
            if screen && self.extends() {
                return None;
            }
        }

        Some(())
    }
    /// Whether extension flags have a meaning. Streams of the first profiles
    /// may carry data there that decoders have to skip.
    pub fn extends(&self) -> bool {
        !(1..4).contains(&self.profile)
    }
    /// Chroma subsampling factors. Pictures without chroma report one.
    pub fn sub(&self) -> (usize, usize) {
        match self.format {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        }
    }
    fn usability(&mut self, r: &mut Bits, layers: usize) -> Option<()> {
        self.pixel_shape(r)?;
        if r.flag()? {
            r.skip(1)?
        }
        self.video_signal(r)?;
        if r.flag()? {
            r.ue()?;
            r.ue()?;
        }
        r.skip(3)?;
        if r.flag()? {
            for _ in 0..4 {
                r.ue()?;
            }
        }
        self.timing(r, layers)?;
        if r.flag()? {
            r.skip(3)?;
            for _ in 0..5 {
                r.ue()?;
            }
        }
        Some(())
    }
    fn pixel_shape(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            let kind = r.get(8)?;
            let mut own = (0, 0);
            if kind == 255 {
                own = (r.get(16)?, r.get(16)?)
            }
            self.shape = crate::shape::listed(kind, own)
        }
        Some(())
    }
    fn video_signal(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            r.skip(3)?;
            let mut signal = crate::color::Signal {
                full: r.flag()?,
                ..Default::default()
            };
            if r.flag()? {
                signal.primaries = r.get(8)?;
                signal.transfer = r.get(8)?;
                signal.matrix = r.get(8)?;
                // Matrix zero means GBR planes, but only with full chroma.
                if signal.matrix == 0 && self.format == 3 {
                    signal.matrix = usize::MAX
                }
            }
            self.signal = Some(signal)
        }
        Some(())
    }
    fn timing(&mut self, r: &mut Bits, layers: usize) -> Option<()> {
        if r.flag()? {
            let units = r.get(32)?;
            let scale = r.get(32)?;
            let fps = scale as f64 / units as f64;
            if (0.001..=1000.).contains(&fps) {
                self.fps = Some(fps)
            }
            if r.flag()? {
                r.ue()?;
            }
            if r.flag()? {
                hrd(r, true, layers)?
            }
        }
        Some(())
    }
}
#[test]
fn crop_units_depend_on_chroma_sampling_and_reject_empty_windows() {
    // ue(1),ue(0),ue(1),ue(0)
    let mut s = Sequence {
        format: 1,
        w: 8,
        h: 6,
        ..Default::default()
    };
    s.crop(&mut Bits::new(&[0x55])).unwrap();
    assert_eq!(s.window, [2, 2, 6, 4]);
    s.format = 2;
    s.crop(&mut Bits::new(&[0x55])).unwrap();
    assert_eq!(s.window, [2, 1, 6, 5]);
    s.w = 2;
    assert!(s.crop(&mut Bits::new(&[0x55])).is_none());
}
