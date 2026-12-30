// Macroblock layer of a slice, ITU-T H.264 sections 7.3.4 and 7.3.5.
// Neighbours are gathered into small caches, so the element decoders and
// predictors do not distinguish frame, field and mixed pictures.
use super::{
    arith::{CODED_BASE, Engine, models},
    deblock::{Filter, Trail},
    frame::*,
    header::{Header, Kind},
    intra::Near,
    params::{Pps, Sps},
    read::Reader,
    sample::Sample,
    tables::*,
    vlc,
};
use crate::pool::Writer;

mod motion;
mod residual;
mod syntax;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Loop filter settings of a slice.
#[derive(Clone, Copy)]
pub struct Rule {
    pub mode: u32,
    pub offsets: [i32; 2],
    pub chroma: [i32; 2],
    /// Switching slices are filtered like intra macroblocks.
    pub strong: bool,
}
/// Per macroblock data that only the current picture needs.
#[derive(Default)]
pub struct Grid {
    /// Luma quantizer including the bit depth offset.
    pub qp: Vec<u8>,
    /// Coded block pattern, with flags for coded DC blocks from bit 8.
    pub cbp: Vec<u16>,
    /// Coefficient counts of the 4x4 blocks of every plane.
    pub counts: Vec<[u8; 48]>,
    /// Luma blocks with coefficients, for the loop filter.
    pub coded: Vec<u16>,
    pub modes: Vec<[i8; 16]>,
    pub chroma: Vec<u8>,
    pub diffs: [Vec<[[u8; 2]; 16]>; 2],
    /// Direct 8x8 blocks.
    pub direct: Vec<u8>,
    pub rules: Vec<Rule>,
}
impl Grid {
    pub fn new(n: usize) -> Self {
        Self {
            qp: vec![0; n],
            cbp: vec![0; n],
            counts: vec![[0; 48]; n],
            coded: vec![0; n],
            modes: vec![[2; 16]; n],
            chroma: vec![0; n],
            diffs: [vec![[[0; 2]; 16]; n], vec![[[0; 2]; 16]; n]],
            direct: vec![0; n],
            rules: vec![],
        }
    }
}
/// A reference picture as seen by a slice.
#[derive(Clone)]
pub struct Ref {
    /// None for the first field of the frame being decoded.
    pub pic: Option<Arc<Picture>>,
    pub side: u8,
    pub poc: [i32; 2],
    pub long: bool,
    pub code: u32,
    pub paired: bool,
    /// It has no motion.
    pub missing: bool,
}
/// How the left macroblock pair relates to the current macroblock.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Mix {
    #[default]
    Same,
    /// Frame macroblock beside a field pair.
    BesideField,
    /// Field macroblock beside a frame pair.
    BesideFrame,
}
/// Position and neighbours of the current macroblock.
#[derive(Clone, Copy, Default)]
pub struct Spot {
    pub at: usize,
    pub x: usize,
    /// Row in the frame. Field pictures use every second row.
    pub y: usize,
    pub field: bool,
    pub left: Option<[usize; 2]>,
    pub mix: Mix,
    pub top: Option<usize>,
    pub right: Option<usize>,
    pub corner: Option<usize>,
    pub corner_row: usize,
}
impl Spot {
    /// Which left macroblock and row adjoins row `y` of `h`.
    #[inline(always)]
    pub fn beside(&self, y: usize, h: usize) -> (usize, usize) {
        match self.mix {
            Mix::Same => (0, y),
            Mix::BesideField => (0, (y + self.y % 2 * h) / 2),
            Mix::BesideFrame => ((2 * y >= h) as usize, 2 * y % h),
        }
    }
}
pub const fn cell(x: usize, y: usize) -> usize {
    12 + x + 8 * y
}
/// Motion of the current macroblock and its neighbours. Cell 12 is the first
/// block, eight cells form a row. References are -1 when a list is unused
/// and -2 outside the slice.
pub struct Cache {
    pub vectors: [[Vector; 40]; 2],
    pub refs: [[i8; 40]; 2],
    pub diffs: [[[u8; 2]; 40]; 2],
}
/// Large buffers reused by every slice.
pub struct Scratch {
    pub coeffs: [i32; 768],
}
impl Default for Scratch {
    fn default() -> Self {
        Self { coeffs: [0; 768] }
    }
}
pub struct Input<'a> {
    pub sps: &'a Sps,
    pub pps: &'a Pps,
    pub header: &'a Header,
    /// Readers for header data, intra and inter residuals.
    pub readers: [Reader<'a>; 3],
    /// Partitions of the slice data that are missing: intra and inter.
    pub lost: [bool; 2],
    pub refs: &'a [Vec<Ref>; 2],
    /// Slice group of every macroblock address.
    pub groups: Option<&'a [u8]>,
    pub poc: [i32; 2],
    /// Work around a coded block flag error of old x264 versions.
    pub legacy: bool,
}
pub struct Slice<'a, 'b, P: Sample> {
    pub i: &'b Input<'a>,
    pub planes: &'b mut [Writer<P>; 3],
    pub motion: &'b mut Motion,
    pub grid: &'b mut Grid,
    pub coeffs: &'b mut [i32; 768],
    pub cols: usize,
    pub own: u32,
    pub s: Spot,
    pub kind: u16,
    pub c: Cache,
    pub counts: [[u8; 40]; 3],
    pub parts: [[u8; 4]; 16],
    pub part_count: usize,
    pub format: usize,
    pub max: [i32; 2],
    pub bias: [i32; 2],
    pub mbaff: bool,
    pub qp: i32,
    pub scales: [[i32; 32]; 3],
    pub implicit: Vec<[[i16; 32]; 32]>,
    r: [Reader<'a>; 3],
    e: Engine<'a>,
    ctx: [u8; 1024],
    delta: bool,
    pub good: bool,
    /// Filters what is finished, for jobs.
    follow: Option<Follow<'b>>,
}
/// What a job needs to finish rows while the picture is being decoded.
pub struct Follow<'a> {
    pub trail: &'a mut Trail,
    pub pic: &'a Picture,
    pub stop: &'a AtomicBool,
}
type Fault = Option<()>;
impl<'a, 'b, P: Sample> Slice<'a, 'b, P> {
    pub fn new(
        i: &'b Input<'a>,
        planes: &'b mut [Writer<P>; 3],
        motion: &'b mut Motion,
        grid: &'b mut Grid,
        scratch: &'b mut Scratch,
        own: u32,
        follow: Option<Follow<'b>>,
    ) -> Self {
        let bias = i.sps.depth.map(|d| 6 * (d as i32 - 8));
        let mut s = Self {
            i,
            planes,
            motion,
            grid,
            coeffs: &mut scratch.coeffs,
            cols: i.sps.cols,
            own,
            s: Spot::default(),
            kind: 0,
            c: Cache {
                vectors: [[[0; 2]; 40]; 2],
                refs: [[-2; 40]; 2],
                diffs: [[[0; 2]; 40]; 2],
            },
            counts: [[0; 40]; 3],
            parts: [[0; 4]; 16],
            part_count: 0,
            format: i.sps.array(),
            max: i.sps.depth.map(|d| (1 << d) - 1),
            bias,
            mbaff: i.sps.mbaff && !i.header.field(),
            qp: i.header.qp + bias[0],
            scales: [[256; 32]; 3],
            implicit: vec![],
            r: i.readers,
            e: Engine::new(&[], 0),
            ctx: [0; 1024],
            delta: false,
            good: true,
            follow,
        };
        if i.header.kind == Kind::B {
            s.distances()
        }
        s
    }
    /// Decode every macroblock of the slice. Returns the number of decoded
    /// macroblocks and whether the data was valid to its end.
    pub fn run(&mut self) -> (usize, bool) {
        let h = self.i.header;
        let field = h.field();
        let total = self.cols * self.i.sps.rows / if field { 2 } else { 1 };
        let mut addr = h.first << self.mbaff as usize;
        let intra = h.kind.intra();
        let cabac = self.i.pps.cabac;
        if cabac {
            let r = &mut self.r[0];
            self.e = Engine::new(r.data, r.pos.div_ceil(8));
            self.ctx = *models(h.model, h.qp)
        }
        let mut done = 0;
        // Macroblocks still to skip, or None before the run was read.
        let mut run = None;
        // A skipped first macroblock of a pair: skip flag of the second.
        let mut ahead = None;
        while addr < total {
            let (x, y) = if self.mbaff {
                (addr / 2 % self.cols, addr / 2 / self.cols * 2 + addr % 2)
            } else {
                let row = addr / self.cols;
                (
                    addr % self.cols,
                    if field {
                        row * 2 + (h.side == 2) as usize
                    } else {
                        row
                    },
                )
            };
            let first = !self.mbaff || addr % 2 == 0;
            self.s.field = field || self.s.field && self.mbaff;
            if self.mbaff && first {
                self.s.field = self.inferred(x, y)
            }
            self.locate(x, y);
            // The motion data of a field pair can be read by the other field.
            if self.motion.slice[self.s.at] != 0 {
                // A repeated macroblock means damage or a redundant copy.
                self.good = false;
                if self.follow.is_some() {
                    return (done, false);
                }
            }
            let mut skip = false;
            if !intra {
                if cabac {
                    skip = match ahead.take() {
                        Some(v) => v,
                        None => self.skip_flag(),
                    };
                    if skip && self.mbaff && first {
                        // The field flag of a pair follows the second skip
                        // flag, but already affects the first macroblock.
                        self.mark(SKIP);
                        self.locate(x, y + 1);
                        let next = self.skip_flag();
                        ahead = Some(next);
                        self.motion.slice[self.s.at - self.cols] = 0;
                        self.locate(x, y);
                        if !next {
                            self.s.field = self.field_flag();
                            self.locate(x, y)
                        }
                    }
                } else {
                    let left = match run {
                        Some(n) => n,
                        None => {
                            let n = self.r[0].ue() as usize;
                            if n > total - addr {
                                return (done, false);
                            }
                            n
                        }
                    };
                    skip = left > 0;
                    run = if skip { Some(left - 1) } else { None };
                    if left == 1 && self.mbaff && first && self.r[0].more() {
                        self.s.field = self.r[0].flag();
                        self.locate(x, y)
                    }
                }
            }
            let ok = if skip {
                self.skip()
            } else {
                if self.mbaff && first {
                    self.s.field = if cabac {
                        self.field_flag()
                    } else {
                        self.r[0].flag()
                    };
                    self.locate(x, y)
                }
                self.macroblock()
            };
            let over = if cabac {
                self.e.over()
            } else {
                self.r.iter().any(Reader::over)
            };
            if ok.is_none() || over {
                self.motion.slice[self.s.at] = 0;
                self.coeffs.fill(0);
                return (done, false);
            }
            done += 1;
            if let Some(f) = &mut self.follow
                && f.trail.step(y)
            {
                f.trail.publish(self.motion, self.cols, f.pic);
                let filter = Filter {
                    planes: self.planes,
                    motion: self.motion,
                    grid: self.grid,
                    cols: self.cols,
                    rows: self.i.sps.rows,
                    side: h.side,
                    mbaff: self.mbaff,
                    format: self.format,
                    luma: 0,
                    depth: self.i.sps.depth,
                };
                f.trail.advance(filter, f.pic);
                if f.stop.load(Ordering::Relaxed) {
                    return (done, false);
                }
            }
            let ended = if cabac {
                (!self.mbaff || !first) && self.e.terminate()
            } else {
                (!skip || run == Some(0)) && !self.r[0].more()
            };
            if ended {
                break;
            }
            addr += 1;
            if let Some(map) = self.i.groups {
                let own = map[addr - 1];
                while addr < total && map[addr] != own {
                    addr += 1
                }
            }
        }
        (done, self.good)
    }
    /// Whether a complete slice used all of its data and nothing more.
    pub fn exact(&self) -> bool {
        let r = &self.r[0];
        if self.i.pps.cabac {
            // The stop bit is the last one that the engine has read. x264 may
            // leave another bit behind it in the same byte.
            let at = self.e.used().wrapping_sub(1);
            at / 8 == r.end / 8 && r.data[at / 8] >> (7 - at % 8) & 1 != 0
        } else {
            !r.more() && !r.over()
        }
    }
    /// Field mode of a pair without its own flag.
    fn inferred(&self, x: usize, y: usize) -> bool {
        let pair = y * self.cols + x;
        let up = 2 * self.cols;
        let known = |i: usize| self.motion.slice[i] == self.own;
        if x > 0 && known(pair - 1) {
            self.motion.kind[pair - 1] & FIELD != 0
        } else {
            pair >= up && known(pair - up) && self.motion.kind[pair - up] & FIELD != 0
        }
    }
    /// Find the neighbours, sections 6.4.9 to 6.4.12.
    fn locate(&mut self, x: usize, y: usize) {
        let w = self.cols;
        let at = y * w + x;
        let field = self.s.field;
        let known = |i: usize| (self.motion.slice[i] == self.own).then_some(i);
        let mut s = Spot {
            at,
            x,
            y,
            field,
            corner_row: 3,
            ..Default::default()
        };
        if !self.mbaff {
            let up = if field { 2 * w } else { w };
            if x > 0 {
                s.left = known(at - 1).map(|i| [i; 2])
            }
            if at >= up {
                s.top = known(at - up);
                if x > 0 {
                    s.corner = known(at - up - 1)
                }
                if x + 1 < w {
                    s.right = known(at - up + 1)
                }
            }
            self.s = s;
            return;
        }
        let pair = (y & !1) * w + x;
        let second = y % 2 != 0;
        let fields = |i: usize| self.motion.kind[i] & FIELD != 0;
        // The macroblock of an upper pair whose last row is adjacent.
        let above = |i: usize| i + if field && !second && fields(i) { 0 } else { w };
        let left = if x > 0 { known(pair - 1) } else { None };
        if let Some(i) = left {
            if fields(i) == field {
                s.left = Some([i + if second { w } else { 0 }; 2])
            } else {
                s.left = Some([i, i + w]);
                s.mix = if field {
                    Mix::BesideFrame
                } else {
                    Mix::BesideField
                }
            }
        }
        let inside = second && !field;
        if pair >= 2 * w {
            let up = pair - 2 * w;
            s.top = known(up).map(above);
            if x > 0 {
                s.corner = known(up - 1).map(above)
            }
            if x + 1 < w {
                s.right = known(up + 1).map(above)
            }
        }
        if inside {
            s.top = Some(pair);
            s.right = None;
            s.corner = left.map(|i| {
                if fields(i) {
                    s.corner_row = 1;
                    i + w
                } else {
                    i
                }
            })
        }
        self.s = s
    }
    /// Record the type of the current macroblock for its neighbours.
    pub fn mark(&mut self, kind: u16) {
        self.kind = kind | if self.s.field { FIELD } else { 0 };
        self.motion.kind[self.s.at] = self.kind;
        self.motion.slice[self.s.at] = self.own
    }
    /// Skipped macroblock of a P or B slice.
    fn skip(&mut self) -> Fault {
        let at = self.s.at;
        self.delta = false;
        self.grid.cbp[at] = 0;
        self.grid.counts[at] = [0; 48];
        self.grid.coded[at] = 0;
        self.grid.chroma[at] = 0;
        self.grid.qp[at] = self.qp as u8;
        if self.i.pps.cabac {
            self.grid.diffs[0][at] = [[0; 2]; 16];
            if self.i.header.kind == Kind::B {
                self.grid.diffs[1][at] = [[0; 2]; 16]
            }
        }
        if self.i.header.kind == Kind::B {
            self.grid.direct[at] = 15;
            self.mark(INTER | SKIP | DIRECT);
            self.borders(2);
            self.direct(15);
            self.keep(2)
        } else {
            self.grid.direct[at] = 0;
            self.mark(INTER | SKIP);
            self.borders(1);
            self.skip_vector();
            self.keep(1)
        }
        self.compensate();
        if self.i.header.kind == Kind::Sp {
            self.switch_inter()
        }
        Some(())
    }
    fn macroblock(&mut self) -> Fault {
        let at = self.s.at;
        let kind = self.i.header.kind;
        let ty = self.mb_type();
        let mut transform8 = self.i.pps.transform8;
        self.grid.direct[at] = 0;
        let ty = match kind {
            Kind::I => ty,
            Kind::Si if ty == 0 => {
                self.mark(NXN | SWITCH);
                self.motion.refs[0][at] = [-1; 4];
                return self.switch_intra();
            }
            Kind::Si => ty - 1,
            Kind::P | Kind::Sp => {
                if ty < 5 {
                    self.mark(INTER);
                    self.borders(1);
                    let fine = self.inter_p(ty as usize)?;
                    self.keep(1);
                    return self.inter(transform8 && !fine);
                }
                ty - 5
            }
            Kind::B => {
                if ty < 23 {
                    self.mark(INTER | if ty == 0 { DIRECT } else { 0 });
                    self.borders(2);
                    transform8 &= self.inter_b(ty as usize)?;
                    self.keep(2);
                    return self.inter(transform8);
                }
                ty - 23
            }
        };
        if ty > 25 {
            return None;
        }
        if !kind.intra() {
            self.motion.refs[0][at] = [-1; 4];
            self.motion.refs[1][at] = [-1; 4];
            if self.i.pps.cabac {
                self.grid.diffs[0][at] = [[0; 2]; 16];
                self.grid.diffs[1][at] = [[0; 2]; 16]
            }
        }
        if ty == 25 {
            self.mark(RAW);
            return self.raw();
        }
        if ty == 0 {
            self.mark(NXN);
            let mut large = false;
            if transform8 {
                large = self.transform_flag();
                if large {
                    self.kind |= LARGE;
                    self.motion.kind[at] = self.kind
                }
            }
            let modes = self.intra_modes(large);
            self.grid.modes[at] = modes;
            let chroma = self.chroma_mode()?;
            let cbp = self.pattern(true)?;
            self.update_quantizer(cbp)?;
            self.residual(cbp, false)?;
            self.intra_blocks(&modes, large)?;
            return self.intra_chroma(chroma);
        }
        self.mark(WHOLE);
        self.grid.modes[at] = [2; 16];
        let chroma = self.chroma_mode()?;
        self.quantizer()?;
        let cbp = (ty as usize - 1) / 4 % 3 * 16 + if ty > 12 { 15 } else { 0 };
        self.residual(cbp, true)?;
        self.intra_whole((ty as u8 - 1) % 4)?;
        self.intra_chroma(chroma)
    }
    /// Everything after the motion data of an inter macroblock.
    fn inter(&mut self, transform8: bool) -> Fault {
        self.grid.chroma[self.s.at] = 0;
        let cbp = self.pattern(false)?;
        if transform8 && cbp & 15 != 0 && self.transform_flag() {
            self.kind |= LARGE;
            self.motion.kind[self.s.at] = self.kind
        }
        self.update_quantizer(cbp)?;
        self.residual(cbp, false)?;
        self.compensate();
        if self.i.header.kind == Kind::Sp {
            self.switch_inter();
            return Some(());
        }
        if cbp != 0 {
            self.inter_residual(cbp)
        }
        Some(())
    }
    fn transform_flag(&mut self) -> bool {
        if !self.i.pps.cabac {
            return self.r[0].flag();
        }
        let n = self.around(|i| self.motion.kind[i] & LARGE != 0);
        self.bin(399 + n) != 0
    }
    pub fn chroma_mode(&mut self) -> Option<u8> {
        let mut v = 0;
        if matches!(self.format, 1 | 2) {
            if self.i.pps.cabac {
                let n = self.around(|i| self.grid.chroma[i] != 0);
                let mut c = 64 + n;
                while v < 3 && self.bin(c) != 0 {
                    c = 67;
                    v += 1
                }
            } else {
                v = self.r[0].ue();
                if v > 3 {
                    return None;
                }
            }
        }
        self.grid.chroma[self.s.at] = v as u8;
        Some(v as u8)
    }
    /// Prediction modes of 4x4 or 8x8 blocks in raster order.
    pub fn intra_modes(&mut self, large: bool) -> [i8; 16] {
        // Mode of a neighbouring block, or -1 when prediction falls back.
        let outer = |mb: usize, b: usize| {
            let kind = self.motion.kind[mb];
            if kind & INTRA == 0 && self.i.pps.constrained || kind & !self.kind & SWITCH != 0 {
                -1
            } else if kind & NXN != 0 {
                self.grid.modes[mb][b]
            } else {
                2
            }
        };
        let left: [i8; 4] = std::array::from_fn(|y| {
            self.s.left.map_or(-1, |m| {
                let (i, row) = self.s.beside(y, 4);
                outer(m[i], row * 4 + 3)
            })
        });
        let top: [i8; 4] = std::array::from_fn(|x| self.s.top.map_or(-1, |m| outer(m, 12 + x)));
        let mut modes = [2; 16];
        for k in (0..16).step_by(if large { 4 } else { 1 }) {
            let (x, y) = BLOCK[k];
            let i = y * 4 + x;
            let a = if x > 0 { modes[i - 1] } else { left[y] };
            let b = if y > 0 { modes[i - 4] } else { top[x] };
            let guess = if a < 0 || b < 0 { 2 } else { a.min(b) };
            let mode = if self.i.pps.cabac {
                if self.bin(68) != 0 {
                    guess
                } else {
                    let v = self.bin(69);
                    let v = v + 2 * self.bin(69);
                    let v = (v + 4 * self.bin(69)) as i8;
                    v + (v >= guess) as i8
                }
            } else if self.r[0].flag() {
                guess
            } else {
                let v = self.r[0].get(3) as i8;
                v + (v >= guess) as i8
            };
            modes[i] = mode;
            if large {
                modes[i + 1] = mode;
                modes[i + 4] = mode;
                modes[i + 5] = mode
            }
        }
        modes
    }
    /// Raw samples, section 7.3.5 with macroblock type I_PCM.
    fn raw(&mut self) -> Fault {
        let at = self.s.at;
        let mut r = self.r[0];
        if self.i.pps.cabac {
            r.pos = self.e.aligned() * 8
        } else {
            r.pos = r.pos.next_multiple_of(8)
        }
        let first = self.luma_plane();
        for p in 0..if self.format == 0 { 1 } else { 3 } {
            let (w, h) = if p == 0 { (16, 16) } else { self.chroma_size() };
            let (base, step) = self.place(p, w, h);
            let bits = self.i.sps.depth[(p > 0) as usize];
            for y in 0..h {
                for v in &mut self.planes[first + p][base + y * step..][..w] {
                    *v = P::clip(r.get(bits) as i32, i32::MAX)
                }
            }
        }
        if r.pos.div_ceil(8) + super::read::PAD > r.data.len() {
            return None;
        }
        if self.i.pps.cabac {
            self.e = Engine::new(r.data, r.pos / 8)
        } else {
            self.r[0] = r
        }
        // The loop filter treats raw samples as quantized with zero.
        self.grid.qp[at] = 0;
        self.grid.cbp[at] = 0x72f;
        self.grid.counts[at] = [16; 48];
        self.grid.coded[at] = u16::MAX;
        self.grid.chroma[at] = 0;
        self.grid.modes[at] = [2; 16];
        self.delta = false;
        Some(())
    }
    pub fn luma_plane(&self) -> usize {
        if self.i.sps.separate {
            self.i.header.plane.min(2)
        } else {
            0
        }
    }
    pub fn chroma_size(&self) -> (usize, usize) {
        match self.format {
            1 => (8, 8),
            2 => (8, 16),
            _ => (16, 16),
        }
    }
    /// First sample and line distance of the macroblock in a plane.
    #[inline(always)]
    pub fn place(&self, p: usize, w: usize, h: usize) -> (usize, usize) {
        let stride = self.cols * if p == 0 { 16 } else { w };
        let s = &self.s;
        if s.field {
            (
                (s.y & !1) * h * stride + s.y % 2 * stride + s.x * w,
                stride * 2,
            )
        } else {
            (s.y * h * stride + s.x * w, stride)
        }
    }
    /// Neighbours whose samples intra prediction may use: the left halves,
    /// then top, top right and top left.
    pub fn usable(&self) -> ([bool; 2], Near) {
        let ok = |m: usize| {
            let kind = self.motion.kind[m];
            !self.i.pps.constrained
                || kind & INTRA != 0 && (kind & SWITCH == 0 || self.kind & SWITCH != 0)
        };
        let mut left = self.s.left.map_or([false; 2], |m| m.map(ok));
        if self.s.mix == Mix::BesideField {
            // Lines alternate between both macroblocks.
            left = [left[0] && left[1]; 2]
        }
        let near = Near {
            left: left[0] && left[1],
            top: self.s.top.is_some_and(ok),
            right: self.s.right.is_some_and(ok),
            corner: self.s.corner.is_some_and(ok),
        };
        (left, near)
    }
}
/// Partitions of a sub-macroblock in 4x4 blocks.
fn sub_shapes(k: usize, shape: usize) -> impl Iterator<Item = [u8; 4]> {
    let (x, y) = (k as u8 % 2 * 2, k as u8 / 2 * 2);
    let (n, w, h) = [(1, 2, 2), (2, 2, 1), (2, 1, 2), (4, 1, 1)][shape];
    (0..n).map(move |i| {
        let (dx, dy) = match shape {
            1 => (0, i),
            2 => (i, 0),
            _ => (i % 2, i / 2),
        };
        [x + dx, y + dy, w, h]
    })
}
/// Expected coefficient count from the left and upper blocks.
#[inline(always)]
fn nearby(counts: &[u8; 40], at: usize) -> usize {
    let (a, b) = (counts[at - 1] as usize, counts[at - 8] as usize);
    let sum = a + b;
    if sum < 64 { (sum + 1) / 2 } else { sum & 63 }
}
