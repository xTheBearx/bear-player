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

mod macroblock;
mod motion;
mod residual;
mod run;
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
impl Default for Cache {
    fn default() -> Self {
        Self {
            vectors: [[[0; 2]; 40]; 2],
            refs: [[-2; 40]; 2],
            diffs: [[[0; 2]; 40]; 2],
        }
    }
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
type Destination<'b, P> = (
    &'b mut [Writer<P>; 3],
    &'b mut Motion,
    &'b mut Grid,
    &'b mut Scratch,
);
type Job<'b> = (u32, Option<Follow<'b>>);
impl<'a, 'b, P: Sample> Slice<'a, 'b, P> {
    pub fn new(i: &'b Input<'a>, dst: Destination<'b, P>, job: Job<'b>) -> Self {
        let bias = i.sps.depth.map(|d| 6 * (d as i32 - 8));
        let mut s = Self::blank(i, dst, job, bias);
        if i.header.kind == Kind::B {
            s.distances()
        }
        s
    }
    fn blank(i: &'b Input<'a>, dst: Destination<'b, P>, job: Job<'b>, bias: [i32; 2]) -> Self {
        Self {
            i,
            planes: dst.0,
            motion: dst.1,
            grid: dst.2,
            coeffs: &mut dst.3.coeffs,
            cols: i.sps.cols,
            own: job.0,
            s: Spot::default(),
            kind: 0,
            c: Cache::default(),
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
            follow: job.1,
        }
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
        let mut s = Spot {
            at,
            x,
            y,
            field,
            corner_row: 3,
            ..Default::default()
        };

        if self.mbaff {
            self.pair_neighbours(&mut s)
        } else {
            self.frame_neighbours(&mut s)
        }
        self.s = s
    }
    fn frame_neighbours(&self, s: &mut Spot) {
        let (x, at, field, w) = (s.x, s.at, s.field, self.cols);
        let known = |i: usize| (self.motion.slice[i] == self.own).then_some(i);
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
    }
    fn pair_neighbours(&self, s: &mut Spot) {
        let (x, y, field, w) = (s.x, s.y, s.field, self.cols);
        let known = |i: usize| (self.motion.slice[i] == self.own).then_some(i);
        let pair = (y & !1) * w + x;
        let second = y % 2 != 0;
        let fields = |i: usize| self.motion.kind[i] & FIELD != 0;
        // The macroblock of an upper pair whose last row is adjacent.
        let above = |i: usize| i + if field && !second && fields(i) { 0 } else { w };
        let left = if x > 0 { known(pair - 1) } else { None };
        self.pair_left(s, left, second);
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
            self.inside_pair(s, pair, left)
        }
    }
    fn pair_left(&self, s: &mut Spot, left: Option<usize>, second: bool) {
        let (w, field) = (self.cols, s.field);
        let fields = |i: usize| self.motion.kind[i] & FIELD != 0;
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
    }
    fn inside_pair(&self, s: &mut Spot, pair: usize, left: Option<usize>) {
        let w = self.cols;
        let fields = |i: usize| self.motion.kind[i] & FIELD != 0;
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
    /// Record the type of the current macroblock for its neighbours.
    pub fn mark(&mut self, kind: u16) {
        self.kind = kind | if self.s.field { FIELD } else { 0 };
        self.motion.kind[self.s.at] = self.kind;
        self.motion.slice[self.s.at] = self.own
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
    if sum < 64 { sum.div_ceil(2) } else { sum & 63 }
}
