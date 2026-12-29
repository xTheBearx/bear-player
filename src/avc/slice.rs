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
    #[inline(always)]
    fn bin(&mut self, i: usize) -> u32 {
        self.e.bin(&mut self.ctx[i])
    }
    /// Count of the left and upper neighbours with a property.
    fn around(&self, f: impl Fn(usize) -> bool) -> usize {
        self.s.left.is_some_and(|l| f(l[0])) as usize + self.s.top.is_some_and(f) as usize
    }
    fn skip_flag(&mut self) -> bool {
        let n = self.around(|i| self.motion.kind[i] & SKIP == 0);
        self.bin(
            if self.i.header.kind == Kind::B {
                24
            } else {
                11
            } + n,
        ) != 0
    }
    fn field_flag(&mut self) -> bool {
        let (w, s) = (self.cols, self.s);
        let pair = (s.y & !1) * w + s.x;
        let known = |i: usize| self.motion.slice[i] == self.own && self.motion.kind[i] & FIELD != 0;
        let n =
            (s.x > 0 && known(pair - 1)) as usize + (pair >= 2 * w && known(pair - 2 * w)) as usize;
        self.bin(70 + n) != 0
    }
    /// Intra macroblock type. `base` is 3 in intra slices.
    fn intra_type(&mut self, base: usize) -> u32 {
        let pure = base == 3;
        let n = if pure {
            self.around(|i| self.motion.kind[i] & NXN == 0 || self.motion.kind[i] & SWITCH != 0)
        } else {
            0
        };
        if self.bin(base + n) == 0 {
            return 0;
        }
        if self.e.terminate() {
            return 25;
        }
        let k = base + if pure { 3 } else { 1 };
        let mut v = 1 + 12 * self.bin(k);
        if self.bin(k + 1) != 0 {
            v += 4 + 4 * self.bin(k + 1 + pure as usize)
        }
        let a = k + 2 + pure as usize;
        v += 2 * self.bin(a);
        v + self.bin(a + pure as usize)
    }
    /// Macroblock type as numbered in tables 7-11, 7-13 and 7-14.
    fn mb_type(&mut self) -> u32 {
        let kind = self.i.header.kind;
        if !self.i.pps.cabac {
            return self.r[0].ue();
        }
        match kind {
            Kind::I => self.intra_type(3),
            Kind::Si => {
                let n = self.around(|i| self.motion.kind[i] & SWITCH == 0);
                if self.bin(n) == 0 {
                    0
                } else {
                    1 + self.intra_type(3)
                }
            }
            Kind::P | Kind::Sp => {
                if self.bin(14) != 0 {
                    5 + self.intra_type(17)
                } else if self.bin(15) == 0 {
                    self.bin(16) * 3
                } else {
                    2 - self.bin(17)
                }
            }
            Kind::B => {
                let n = self.around(|i| self.motion.kind[i] & DIRECT == 0);
                if self.bin(27 + n) == 0 {
                    return 0;
                }
                if self.bin(30) == 0 {
                    return 1 + self.bin(32);
                }
                let mut v = self.bin(31);
                for _ in 0..3 {
                    v = 2 * v + self.bin(32)
                }
                match v {
                    0..=7 => 3 + v,
                    13 => 23 + self.intra_type(32),
                    14 => 11,
                    15 => 22,
                    _ => 2 * v + self.bin(32) - 4,
                }
            }
        }
    }
    /// Sub-macroblock type, tables 7-17 and 7-18.
    fn sub_type(&mut self) -> u32 {
        if !self.i.pps.cabac {
            return self.r[0].ue();
        }
        if self.i.header.kind != Kind::B {
            return if self.bin(21) != 0 {
                0
            } else if self.bin(22) == 0 {
                1
            } else {
                3 - self.bin(23)
            };
        }
        if self.bin(36) == 0 {
            return 0;
        }
        if self.bin(37) == 0 {
            return 1 + self.bin(39);
        }
        let mut v = 3;
        if self.bin(38) != 0 {
            if self.bin(39) != 0 {
                return 11 + self.bin(39);
            }
            v += 4
        }
        v += 2 * self.bin(39);
        v + self.bin(39)
    }
    /// Reference index of an 8x8 block. `own` holds the indices and direct
    /// blocks already known in this macroblock.
    fn ref_index(&mut self, l: usize, k: usize, count: usize, known: &[i8; 4]) -> Option<i8> {
        if count < 2 {
            return Some(0);
        }
        if !self.i.pps.cabac {
            let r = &mut self.r[0];
            let v = if count == 2 { 1 - r.get(1) } else { r.ue() };
            return ((v as usize) < count).then_some(v as i8);
        }
        let outer = |mb: usize, b: usize| {
            let far = !self.s.field && self.motion.kind[mb] & FIELD != 0;
            self.grid.direct[mb] >> b & 1 == 0 && self.motion.refs[l][mb][b] >> far as u32 > 0
        };
        let left = if k % 2 == 1 {
            known[k - 1] > 0
        } else {
            self.s.left.is_some_and(|m| {
                let (i, row) = self.s.beside(k / 2, 2);
                outer(m[i], row * 2 + 1)
            })
        };
        let top = if k > 1 {
            known[k - 2] > 0
        } else {
            self.s.top.is_some_and(|m| outer(m, 2 + k))
        };
        let mut c = 54 + left as usize + 2 * top as usize;
        let mut v = 0;
        while self.bin(c) != 0 {
            c = 58 + (v > 0) as usize;
            v += 1;
            if v as usize >= count {
                return None;
            }
        }
        Some(v)
    }
    fn vector_diff(&mut self, l: usize, at: usize) -> Vector {
        if !self.i.pps.cabac {
            let r = &mut self.r[0];
            return [r.se() as i16, r.se() as i16];
        }
        let (a, b) = (self.c.diffs[l][at - 1], self.c.diffs[l][at - 8]);
        std::array::from_fn(|i| {
            let sum = a[i] as u32 + b[i] as u32;
            self.e.mvd(&mut self.ctx, 40 + 7 * i, sum) as i16
        })
    }
    pub fn pattern(&mut self, intra: bool) -> Option<usize> {
        if !self.i.pps.cabac {
            let v = self.r[0].ue() as usize;
            return if matches!(self.format, 1 | 2) {
                CBP[!intra as usize].get(v)
            } else {
                CBP_LUMA[!intra as usize].get(v)
            }
            .map(|&v| v as usize);
        }
        // Unavailable neighbours count as coded luma without chroma.
        let l: [usize; 2] = match self.s.left {
            Some(m) => std::array::from_fn(|y| {
                let (i, row) = self.s.beside(y, 2);
                self.grid.cbp[m[i]] as usize >> (2 * row + 1) & 1
            }),
            None => [1; 2],
        };
        let t = self.s.top.map_or(15, |m| self.grid.cbp[m] as usize) >> 2;
        let mut v = 0usize;
        for i in 0..4 {
            let a = if i % 2 == 0 {
                l[i / 2]
            } else {
                v >> (i - 1) & 1
            };
            let b = if i < 2 { t >> i & 1 } else { v >> (i - 2) & 1 };
            v |= (self.bin(76 - a - 2 * b) as usize) << i
        }
        if matches!(self.format, 1 | 2) {
            let near = |n: u16, k: usize| {
                let left = self
                    .s
                    .left
                    .is_some_and(|m| self.grid.cbp[m[0]] >> 4 & 3 >= n);
                let top = self.s.top.is_some_and(|m| self.grid.cbp[m] >> 4 & 3 >= n);
                k + left as usize + 2 * top as usize
            };
            let (first, second) = (near(1, 77), near(2, 81));
            if self.bin(first) != 0 {
                v += 16 << self.bin(second)
            }
        }
        Some(v)
    }
    fn quantizer(&mut self) -> Fault {
        let limit = 52 + self.bias[0];
        let delta = if self.i.pps.cabac {
            let mut v = 0;
            let mut c = 60 + self.delta as usize;
            while self.bin(c) != 0 {
                c = 62 + (v > 0) as usize;
                v += 1;
                if v > 2 * limit {
                    return None;
                }
            }
            self.delta = v != 0;
            if v % 2 == 1 { (v + 1) / 2 } else { -v / 2 }
        } else {
            self.r[0].se()
        };
        if delta.abs() > limit {
            return None;
        }
        self.qp = (self.qp + delta).rem_euclid(limit);
        Some(())
    }
    /// Read the quantizer change that follows a coded block pattern.
    pub fn update_quantizer(&mut self, cbp: usize) -> Fault {
        if cbp != 0 {
            return self.quantizer();
        }
        self.delta = false;
        Some(())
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
    /// Read coefficient counts around the macroblock.
    fn count_borders(&mut self, planes: usize) {
        let intra = self.kind & INTRA != 0;
        let cabac = self.i.pps.cabac;
        // Flags count as set outside the slice for intra macroblocks, while
        // variable length codes need to know about missing neighbours.
        let none = match (cabac, intra) {
            (true, true) => 1,
            (true, false) => 0,
            _ => 64,
        };
        // Partitioned slices hide inter neighbours from intra macroblocks.
        let hide = intra && self.i.pps.constrained && self.i.header.partitioned;
        for p in 0..planes {
            let rows = if p == 0 || self.format == 3 {
                4
            } else {
                2 * self.format
            };
            let cols = if p == 0 || self.format == 3 { 4 } else { 2 };
            let c = &mut self.counts[p];
            let shown = |mb: usize, b: usize| {
                if hide && self.motion.kind[mb] & INTRA == 0 {
                    0
                } else {
                    self.grid.counts[mb][p * 16 + b]
                }
            };
            match self.s.top {
                Some(m) => {
                    for x in 0..cols {
                        c[cell(x, 0) - 8] = shown(m, (rows - 1) * 4 + x)
                    }
                }
                None => c[4..8].fill(none),
            }
            for y in 0..rows {
                c[cell(0, y) - 1] = match self.s.left {
                    Some(m) => {
                        let (i, row) = self.s.beside(y, rows);
                        shown(m[i], row * 4 + cols - 1)
                    }
                    None => none,
                }
            }
        }
    }
    /// Coded flags of 8x8 blocks ignore neighbours with 4x4 transforms.
    fn hide_small_borders(&mut self) {
        let intra = self.kind & INTRA != 0;
        let flag = |mb: usize| {
            let kind = self.motion.kind[mb];
            if kind & LARGE != 0 {
                None
            } else if self.i.legacy {
                Some(intra as u8)
            } else {
                Some((kind & RAW != 0) as u8)
            }
        };
        for p in 0..3 {
            if let Some(m) = self.s.top
                && let Some(v) = flag(m)
            {
                self.counts[p][4..8].fill(v)
            }
            if let Some(m) = self.s.left {
                for y in 0..4 {
                    if let Some(v) = flag(m[self.s.beside(y, 4).0]) {
                        self.counts[p][cell(0, y) - 1] = v
                    }
                }
            }
        }
    }
    /// Parse all coefficients of the macroblock into the scratch buffer.
    pub fn residual(&mut self, cbp: usize, whole: bool) -> Fault {
        let at = self.s.at;
        self.grid.qp[at] = self.qp as u8;
        self.counts = [[0; 40]; 3];
        // The partition with these residuals may be missing.
        let absent = self.i.header.partitioned
            && self.i.lost[(self.kind & INTRA == 0) as usize]
            && (cbp != 0 || whole);
        if absent {
            self.good = false
        }
        if cbp == 0 && !whole || absent {
            self.grid.cbp[at] = 0;
            self.grid.counts[at] = [0; 48];
            self.grid.coded[at] = 0;
            return Some(());
        }
        let planes = if self.format == 0 { 1 } else { 3 };
        self.count_borders(planes);
        let large = self.kind & LARGE != 0;
        if self.format == 3 && large && self.i.pps.cabac {
            self.hide_small_borders()
        }
        let mut flags = cbp as u16;
        for p in 0..if self.format == 3 { 3 } else { 1 } {
            self.luma_residual(p, cbp, whole, &mut flags)?
        }
        if matches!(self.format, 1 | 2) && cbp > 15 {
            self.chroma_residual(cbp, &mut flags)?
        }
        self.grid.cbp[at] = flags;
        let counts = &mut self.grid.counts[at];
        for p in 0..planes {
            for y in 0..4 {
                counts[p * 16 + y * 4..][..4]
                    .copy_from_slice(&self.counts[p][cell(0, y)..cell(4, y)])
            }
        }
        let mut coded = 0;
        for (i, &n) in counts[..16].iter().enumerate() {
            coded |= ((n != 0) as u16) << i
        }
        if large && !self.i.pps.cabac {
            // Interleaved parts of an 8x8 block count as one for the filter.
            for mask in [0x33, 0xcc, 0x3300, 0xcc00] {
                if coded & mask != 0 {
                    coded |= mask
                }
            }
        }
        self.grid.coded[at] = coded;
        Some(())
    }
    /// Whether samples are coded without transform and quantization.
    pub fn lossless(&self) -> bool {
        self.i.sps.lossless && self.qp == 0
    }
    fn switching(&self) -> bool {
        self.i.header.kind == Kind::Sp && self.kind & INTER != 0 || self.kind & SWITCH != 0
    }
    /// Quantizer including the depth offset for a chroma plane.
    pub fn chroma_quantizer(&self, p: usize) -> i32 {
        chroma_qp(
            self.qp,
            self.i.pps.chroma[p - 1],
            self.bias[0],
            self.bias[1],
        )
    }
    fn luma_residual(&mut self, p: usize, cbp: usize, whole: bool, flags: &mut u16) -> Fault {
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let intra = self.kind & INTRA != 0;
        let q = if p == 0 {
            self.qp
        } else {
            self.chroma_quantizer(p)
        };
        // Keep plain levels when the reconstruction does the scaling.
        let plain = self.lossless() || self.switching();
        let shift = (q / 6) as u32;
        // Lists for the planes of 4:4:4 pictures follow each other.
        let list = p + if self.i.sps.separate {
            self.luma_plane()
        } else {
            0
        };
        let pps = self.i.pps;
        let four = &pps.scales.four[list + if intra { 0 } else { 3 }][q as usize % 6];
        let category = [0, 6, 10][p];
        // Intra residuals of partitioned slices come from another reader.
        let source = if !self.i.header.partitioned {
            0
        } else if intra {
            1
        } else {
            2
        };
        let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
        let counts = &mut self.counts[p];
        let scan = &SCAN4[field];
        if whole {
            let mut dc = [0; 16];
            let put = |i: usize, v: i32| dc[scan[i & 15] as usize] = v;
            let n = if cabac {
                let near = |m: Option<usize>| {
                    m.map_or(intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize
                };
                let c =
                    CODED_BASE[category] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);
                if self.e.bin(&mut self.ctx[c]) != 0 {
                    self.e.block(&mut self.ctx, category, self.s.field, 16, put)
                } else {
                    0
                }
            } else {
                vlc::block(&mut self.r[source], nearby(counts, 12), 16, put)?
            };
            if n > 0 {
                *flags |= 256 << p;
                if !plain {
                    dc = super::transform::luma_dc(&dc, four[0] << shift)
                }
                for (k, c) in coeffs.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let (x, y) = BLOCK[k];
                    c[0] = dc[y * 4 + x]
                }
            }
        }
        if self.kind & LARGE != 0 {
            let eight = &pps.scales.eight[list * 2 + !intra as usize][q as usize % 6];
            let scan = &SCAN8[field];
            for k in 0..4 {
                if cbp >> k & 1 == 0 {
                    continue;
                }
                let (x, y) = BLOCK[k * 4];
                let at = cell(x, y);
                let c: &mut [i32; 64] = (&mut coeffs[k * 64..][..64]).try_into().unwrap();
                let mut put = |i: usize, v: i32| {
                    let i = scan[i & 63] as usize;
                    c[i] = if plain {
                        v
                    } else {
                        (v.wrapping_mul(eight[i]) << shift).wrapping_add(32) >> 6
                    }
                };
                if cabac {
                    let category = [5, 9, 13][p];
                    let mut n = 0;
                    if self.format != 3 || {
                        let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                        self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) != 0
                    } {
                        n = self.e.block(&mut self.ctx, category, self.s.field, 64, put)
                    }
                    for at in [at, at + 1, at + 8, at + 9] {
                        counts[at] = n as u8
                    }
                } else {
                    for (j, at) in [at, at + 1, at + 8, at + 9].into_iter().enumerate() {
                        let near = nearby(counts, at);
                        let n =
                            vlc::block(&mut self.r[source], near, 16, |i, v| put(4 * i + j, v))?;
                        counts[at] = n as u8
                    }
                }
            }
            return Some(());
        }
        let first = whole as usize;
        for k in 0..16 {
            if cbp >> (k / 4) & 1 == 0 {
                continue;
            }
            let (x, y) = BLOCK[k];
            let at = cell(x, y);
            let c: &mut [i32; 16] = (&mut coeffs[k * 16..][..16]).try_into().unwrap();
            let put = |i: usize, v: i32| {
                let i = scan[(i + first) & 15] as usize;
                c[i] = if plain {
                    v
                } else {
                    (v.wrapping_mul(four[i]) << shift).wrapping_add(8) >> 4
                }
            };
            counts[at] = if cabac {
                let category = category + 2 - first;
                let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                if self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) == 0 {
                    continue;
                }
                self.e
                    .block(&mut self.ctx, category, self.s.field, 16 - first, put)
            } else {
                vlc::block(&mut self.r[source], nearby(counts, at), 16 - first, put)?
            } as u8
        }
        Some(())
    }
    fn chroma_residual(&mut self, cbp: usize, flags: &mut u16) -> Fault {
        let cabac = self.i.pps.cabac;
        let intra = self.kind & INTRA != 0;
        let source = match (self.i.header.partitioned, intra) {
            (false, _) => 0,
            (_, true) => 1,
            _ => 2,
        };
        let tall = self.format == 2;
        let blocks = 4 * self.format;
        let plain = self.lossless() || self.switching();
        let pps = self.i.pps;
        for p in 1..3 {
            let mut dc = [0; 8];
            let put = |i: usize, v: i32| dc[i & 7] = v;
            let n = if cabac {
                let near = |m: Option<usize>| {
                    m.map_or(intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize
                };
                let c = CODED_BASE[3] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);
                if self.e.bin(&mut self.ctx[c]) != 0 {
                    self.e.block(&mut self.ctx, 3, self.s.field, blocks, put)
                } else {
                    0
                }
            } else {
                vlc::block(&mut self.r[source], 17 + tall as usize, blocks, put)?
            };
            if n == 0 {
                continue;
            }
            *flags |= 256 << p;
            let q = self.chroma_quantizer(p) + if tall { 3 } else { 0 };
            if !plain {
                let four = &pps.scales.four[p + if intra { 0 } else { 3 }][q as usize % 6];
                dc = super::transform::chroma_dc(&dc, four[0] << (q / 6), tall)
            } else if tall {
                let c = dc;
                dc = [c[0], c[2], c[1], c[5], c[3], c[6], c[4], c[7]]
            }
            for (k, &v) in dc[..blocks].iter().enumerate() {
                self.coeffs[p * 256 + k * 16] = v
            }
        }
        if cbp < 32 {
            return Some(());
        }
        let scan = &SCAN4[self.s.field as usize];
        for p in 1..3 {
            let q = self.chroma_quantizer(p);
            let four = &pps.scales.four[p + if intra { 0 } else { 3 }][q as usize % 6];
            let shift = (q / 6) as u32;
            let counts = &mut self.counts[p];
            for k in 0..blocks {
                let at = cell(k % 2, k / 2);
                let c = &mut self.coeffs[p * 256 + k * 16..][..16];
                let put = |i: usize, v: i32| {
                    let i = scan[(i + 1) & 15] as usize;
                    c[i] = if plain {
                        v
                    } else {
                        (v.wrapping_mul(four[i]) << shift).wrapping_add(8) >> 4
                    }
                };
                counts[at] = if cabac {
                    let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                    if self.e.bin(&mut self.ctx[CODED_BASE[4] + c]) == 0 {
                        continue;
                    }
                    self.e.block(&mut self.ctx, 4, self.s.field, 15, put)
                } else {
                    vlc::block(&mut self.r[source], nearby(counts, at), 15, put)?
                } as u8
            }
        }
        Some(())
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
    /// Decode motion data of a P macroblock. Returns whether blocks smaller
    /// than 8x8 are present.
    fn inter_p(&mut self, ty: usize) -> Option<bool> {
        let count = self.i.header.active[0] << (self.mbaff && self.s.field) as usize;
        if ty < 3 {
            let shapes: &[[u8; 4]] = [
                &[[0, 0, 4, 4]][..],
                &[[0, 0, 4, 2], [0, 2, 4, 2]],
                &[[0, 0, 2, 4], [2, 0, 2, 4]],
            ][ty];
            let mut known = [0i8; 4];
            for s in shapes {
                let k = s[0] as usize / 2 + s[1] as usize;
                let r = self.ref_index(0, k, count, &known)?;
                known[k] = r;
                if ty != 2 {
                    known[k + 1] = r
                }
                self.fill_ref(0, *s, r)
            }
            for &s in shapes {
                self.vector(0, s, ty)
            }
            self.set_parts(shapes);
            if ty > 0 {
                self.kind |= SPLIT
            }
            return Some(false);
        }
        self.kind |= SPLIT;
        let mut subs = [0; 4];
        for s in &mut subs {
            *s = self.sub_type() as usize;
            if *s > 3 {
                return None;
            }
        }
        let mut known = [0i8; 4];
        for k in 0..4 {
            if ty != 4 {
                known[k] = self.ref_index(0, k, count, &known)?
            }
            let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
            self.fill_ref(0, s, known[k])
        }
        self.part_count = 0;
        for (k, &s) in subs.iter().enumerate() {
            self.sub_vectors(0, k, s);
            self.sub_parts(k, s)
        }
        let fine = subs.iter().any(|&s| s > 0);
        if fine {
            self.kind |= FINE
        }
        Some(fine)
    }
    /// Decode motion data of a B macroblock. Returns whether an 8x8
    /// transform is allowed.
    fn inter_b(&mut self, ty: usize) -> Option<bool> {
        let shift = (self.mbaff && self.s.field) as usize;
        let counts = self.i.header.active.map(|n| n << shift);
        if ty == 0 {
            self.grid.direct[self.s.at] = 15;
            self.direct(15);
            self.clear_diffs([0, 0, 4, 4]);
            return Some(self.i.sps.direct8);
        }
        self.clear_diffs([0, 0, 4, 4]);
        // Lists used by both partitions, one bit each.
        const USED: [[u8; 2]; 9] = [
            [1, 1],
            [2, 2],
            [1, 2],
            [2, 1],
            [1, 3],
            [2, 3],
            [3, 1],
            [3, 2],
            [3, 3],
        ];
        if ty < 22 {
            let (shapes, used, shape): (&[[u8; 4]], [u8; 2], usize) = if ty < 4 {
                (&[[0, 0, 4, 4]], [ty as u8; 2], 0)
            } else if ty % 2 == 0 {
                (&[[0, 0, 4, 2], [0, 2, 4, 2]], USED[ty / 2 - 2], 1)
            } else {
                (&[[0, 0, 2, 4], [2, 0, 2, 4]], USED[ty / 2 - 2], 2)
            };
            for l in 0..2 {
                let mut known = [0i8; 4];
                for (s, used) in shapes.iter().zip(used) {
                    let k = s[0] as usize / 2 + s[1] as usize;
                    let r = if used >> l & 1 != 0 {
                        self.ref_index(l, k, counts[l], &known)?
                    } else {
                        -1
                    };
                    known[k] = r;
                    if shape != 2 {
                        known[k + 1] = r
                    }
                    self.fill_ref(l, *s, r)
                }
            }
            for l in 0..2 {
                for (&s, used) in shapes.iter().zip(used) {
                    if used >> l & 1 != 0 {
                        self.vector(l, s, shape)
                    } else {
                        self.fill_vector(l, s, [0; 2])
                    }
                }
            }
            self.set_parts(shapes);
            if shape > 0 {
                self.kind |= SPLIT
            }
            return Some(true);
        }
        self.kind |= SPLIT;
        // Lists and shape of the sub-macroblock types.
        const SUBS: [(u8, usize); 13] = [
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (1, 1),
            (1, 2),
            (2, 1),
            (2, 2),
            (3, 1),
            (3, 2),
            (1, 3),
            (2, 3),
            (3, 3),
        ];
        let mut subs = [(0, 0); 4];
        let mut direct = 0;
        for (k, s) in subs.iter_mut().enumerate() {
            let v = self.sub_type() as usize;
            *s = *SUBS.get(v)?;
            direct |= ((v == 0) as u8) << k
        }
        self.part_count = 0;
        self.grid.direct[self.s.at] = direct;
        if direct != 0 {
            self.direct(direct)
        }
        for l in 0..2 {
            let mut known = [0i8; 4];
            for k in 0..4 {
                if direct >> k & 1 != 0 {
                    continue;
                }
                known[k] = if subs[k].0 >> l & 1 != 0 {
                    self.ref_index(l, k, counts[l], &known)?
                } else {
                    -1
                };
                let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
                self.fill_ref(l, s, known[k])
            }
        }
        for l in 0..2 {
            for (k, s) in subs.iter().enumerate() {
                if s.0 == 0 {
                    continue;
                }
                if s.0 >> l & 1 != 0 {
                    self.sub_vectors(l, k, s.1)
                } else {
                    let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
                    self.fill_vector(l, s, [0; 2])
                }
            }
        }
        let mut fine = false;
        for (k, s) in subs.iter().enumerate() {
            if s.0 != 0 {
                self.sub_parts(k, s.1);
                fine |= s.1 > 0
            }
        }
        if fine {
            self.kind |= FINE
        }
        Some(!fine && (direct == 0 || self.i.sps.direct8))
    }
    fn set_parts(&mut self, shapes: &[[u8; 4]]) {
        self.parts[..shapes.len()].copy_from_slice(shapes);
        self.part_count = shapes.len()
    }
    fn sub_parts(&mut self, k: usize, shape: usize) {
        for s in sub_shapes(k, shape) {
            self.parts[self.part_count] = s;
            self.part_count += 1
        }
    }
    fn sub_vectors(&mut self, l: usize, k: usize, shape: usize) {
        for s in sub_shapes(k, shape) {
            self.vector(l, s, 3)
        }
    }
    fn fill_ref(&mut self, l: usize, [x, y, w, h]: [u8; 4], r: i8) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.refs[l][at..at + w as usize].fill(r)
        }
    }
    pub fn fill_vector(&mut self, l: usize, [x, y, w, h]: [u8; 4], v: Vector) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.vectors[l][at..at + w as usize].fill(v)
        }
    }
    fn fill_diff(&mut self, l: usize, [x, y, w, h]: [u8; 4], v: [u8; 2]) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.diffs[l][at..at + w as usize].fill(v)
        }
    }
    fn clear_diffs(&mut self, s: [u8; 4]) {
        if self.i.pps.cabac {
            self.fill_diff(0, s, [0; 2]);
            self.fill_diff(1, s, [0; 2])
        }
    }
    /// Predict and read the vector of one partition.
    fn vector(&mut self, l: usize, s: [u8; 4], shape: usize) {
        let at = cell(s[0] as usize, s[1] as usize);
        let guess = self.predict(l, s, shape, self.c.refs[l][at]);
        let diff = self.vector_diff(l, at);
        let v = [
            guess[0].wrapping_add(diff[0]),
            guess[1].wrapping_add(diff[1]),
        ];
        self.fill_vector(l, s, v);
        if self.i.pps.cabac {
            let diff = diff.map(|v| v.unsigned_abs().min(127) as u8);
            self.fill_diff(l, s, diff)
        }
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
