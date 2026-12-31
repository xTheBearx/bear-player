//! Tile, partition and mode information syntax (sections 5.11.1 to 5.11.33).
use super::cdf::Cdfs;
use super::header::*;
use super::inter::Scale;
use super::mvpred::{Mv, Projected, Stack};
use super::residual::{Coeffs, Unit};
use super::symbol::Symbols;
use super::tables::*;

mod inter;
mod intra;
mod palette;
mod restoration;
mod transform;

mod log;
mod partition;
mod references;
mod vectors;
pub use log::{Log, Mark};

/// Values of `Mi::mode`.
#[rustfmt::skip]
pub mod modes {
    pub const DC: u8 = 0; pub const V: u8 = 1; pub const H: u8 = 2;
    pub const D67: u8 = 8; pub const SMOOTH: u8 = 9; pub const SMOOTH_V: u8 = 10;
    pub const SMOOTH_H: u8 = 11; pub const PAETH: u8 = 12; pub const CFL: u8 = 13;
    pub const NEAREST: u8 = 14; pub const NEAR: u8 = 15; pub const GLOBAL: u8 = 16;
    pub const NEW: u8 = 17; pub const NEAREST_NEAREST: u8 = 18; pub const NEAR_NEAR: u8 = 19;
    pub const NEAREST_NEW: u8 = 20; pub const NEW_NEAREST: u8 = 21; pub const NEAR_NEW: u8 = 22;
    pub const NEW_NEAR: u8 = 23; pub const GLOBAL_GLOBAL: u8 = 24; pub const NEW_NEW: u8 = 25;
}
use modes::*;
pub const BLOCK_8X8: usize = 3;
const BLOCK_32X32: usize = 9;
pub const BLOCK_64X64: usize = 12;
const BLOCK_128X128: usize = 15;
pub const TX_64X64: usize = 4;

/// Mode information of a block, repeated for each 4x4 unit it covers.
#[derive(Clone, Copy)]
pub struct Mi {
    pub size: u8,
    pub mode: u8,
    pub uv_mode: u8,
    /// Reference names: 0 is intra, -1 none and -2 not decoded yet.
    pub refs: [i8; 2],
    pub mv: [Mv; 2],
    pub inter: bool,
    pub skip: bool,
    skip_mode: bool,
    pub segment: u8,
    pub filter: [u8; 2],
    palette: [u8; 2],
    group_idx: bool,
    compound_idx: bool,
    /// Loop filter level changes.
    pub delta_lf: [i8; 4],
}
impl Mi {
    pub const EMPTY: Self = Self {
        size: 0,
        mode: 0,
        uv_mode: 0,
        refs: [-2; 2],
        mv: [Mv { y: 0, x: 0 }; 2],
        inter: false,
        skip: false,
        skip_mode: false,
        segment: 0,
        filter: [0; 2],
        palette: [0; 2],
        group_idx: false,
        compound_idx: false,
        delta_lf: [0; 4],
    };
    pub fn written(&self) -> bool {
        self.refs[0] != -2
    }
}
/// How the two predictions of a block are combined.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Compound {
    Wedge,
    Difference,
    #[default]
    Average,
    Intra,
    Distance,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    #[default]
    Simple,
    Overlapped,
    Warped,
}
/// The block being parsed or reconstructed.
#[derive(Clone, Copy)]
pub struct Block {
    pub mi: Mi,
    pub row: usize,
    pub col: usize,
    pub w4: usize,
    pub h4: usize,
    pub chroma: bool,
    pub up: bool,
    pub left: bool,
    pub up_uv: bool,
    pub left_uv: bool,
    pub lossless: bool,
    pub intrabc: bool,
    pub angle: [i32; 2],
    pub cfl: [i32; 2],
    pub filter_intra: Option<usize>,
    pub tx: usize,
    pub interintra: Option<u8>,
    pub compound: Compound,
    pub wedge: usize,
    pub wedge_sign: usize,
    pub mask_inverse: bool,
    pub motion: Motion,
    pub warp: Option<[i32; 6]>,
}
/// A tile in units of 4x4 samples.
#[derive(Clone, Copy, Default)]
pub struct Area {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
}
/// Loop restoration of one unit.
#[derive(Clone, Copy, Default)]
pub struct Restore {
    pub kind: u8,
    pub wiener: [[i8; 3]; 2],
    pub set: u8,
    pub weights: [i8; 2],
}
/// Entropy contexts along one edge of the current superblock row or column.
#[derive(Clone, Default)]
pub struct Edge {
    pub level: [Vec<u8>; 3],
    pub dc: [Vec<u8>; 3],
    predicted: Vec<bool>,
    colors: [Vec<[u16; 8]>; 2],
}
impl Edge {
    pub fn reset(&mut self, n: usize) {
        for v in self.level.iter_mut().chain(&mut self.dc) {
            v.clear();
            v.resize(n, 0);
        }
        self.predicted.clear();
        self.predicted.resize(n, false);
        for v in &mut self.colors {
            v.resize(n, [0; 8]);
        }
    }
}
pub struct ColorMap(pub Box<[u8; 64 * 64]>);
impl Default for ColorMap {
    fn default() -> Self {
        Self(Box::new([0; 64 * 64]))
    }
}
pub struct TxTypes(pub [u8; 32 * 32]);
impl Default for TxTypes {
    fn default() -> Self {
        Self([0; 32 * 32])
    }
}
pub struct Decoded(pub [[u64; 34]; 3]);
impl Default for Decoded {
    fn default() -> Self {
        Self([[0; 34]; 3])
    }
}
/// Buffers for parsing.
#[derive(Default)]
pub struct Scratch {
    pub above: Edge,
    pub left: Edge,
    pub coeffs: Box<Coeffs>,
    /// Palette indices of luma and chroma, 64 to a row.
    color_map: [ColorMap; 2],
    colors: [[u16; 8]; 3],
    /// Transform types of the current 128x128 area.
    pub tx_types: Box<TxTypes>,
    pub log: Log,
}
/// How far a tile is parsed and what adapted on the way.
pub struct Cursor<'a> {
    pub sym: Symbols<'a>,
    pub cdf: Box<Cdfs>,
    pub area: Area,
    /// Quantiser index with the changes of superblocks.
    pub q: usize,
    delta_lf: [i8; 4],
    lr_wiener: [[[i8; 3]; 2]; 3],
    lr_weights: [[i8; 2]; 3],
}
impl<'a> Cursor<'a> {
    pub fn new(h: &Header, area: Area, cdf: Box<Cdfs>, data: &'a [u8]) -> Self {
        Self {
            sym: Symbols::new(data, !h.disable_cdf_update),
            cdf,
            area,
            q: h.q,
            delta_lf: [0; 4],
            lr_wiener: [[[3, -7, 15]; 2]; 3],
            lr_weights: [[-32, 31]; 3],
        }
    }
}
/// What parsing finds out about each 4x4 block, and about larger areas.
#[derive(Default)]
pub struct Maps {
    pub mi: Vec<Mi>,
    /// Length of rows of `mi` and of the other maps in 4x4 units.
    pub stride: usize,
    pub inter_tx: Vec<u8>,
    pub cdef: Vec<i8>,
    pub restore: [Vec<Restore>; 3],
}
impl Maps {
    pub fn prepare(&mut self, s: &Sequence, h: &Header) {
        self.stride = h.mi_cols.next_multiple_of(32);
        let cells = self.stride * h.mi_rows.next_multiple_of(32);
        self.mi.clear();
        self.mi.resize(cells, Mi::EMPTY);
        self.inter_tx.resize(cells, 0);
        self.cdef.clear();
        self.cdef.resize(cells / 256, -1);
        for (i, v) in self.restore.iter_mut().enumerate() {
            v.clear();
            if i < s.planes() && h.lr_type[i] != NONE {
                let (a, b) = restore_units(s, h, i);
                v.resize(a * b, Restore::default());
            }
        }
    }
}
/// A row of superblocks in a tile that is being parsed.
pub struct Tile<'a, 'd> {
    pub s: &'a Sequence,
    pub h: &'a Header,
    pub c: &'a mut Cursor<'d>,
    pub m: &'a mut Maps,
    /// Segments of an earlier frame, if they can predict.
    pub previous_segments: Option<&'a [u8]>,
    pub scales: &'a [Scale; 7],
    pub field: &'a [Projected],
    /// Frames from each reference to this one.
    pub distance: [i32; 8],
    pub b: Block,
    /// Modes above and to the left of the block.
    above: Option<Mi>,
    before: Option<Mi>,
    pub t: &'a mut Scratch,
    read_deltas: bool,
    /// Set when the stream asks for something impossible.
    pub damaged: bool,
}
/// Frames from each reference to the current one.
pub fn distances(s: &Sequence, h: &Header) -> [i32; 8] {
    std::array::from_fn(|i| s.distance(h.order, h.hints[i]))
}
impl<'a, 'd> Tile<'a, 'd> {
    pub fn new(
        picture: super::Picture<'a>,
        c: &'a mut Cursor<'d>,
        m: &'a mut Maps,
        previous_segments: Option<&'a [u8]>,
        field: &'a [Projected],
        t: &'a mut Scratch,
    ) -> Self {
        let super::Picture { s, h, scales, .. } = picture;
        t.left.reset(32);
        Self {
            s,
            h,
            c,
            m,
            previous_segments,
            scales,
            field,
            distance: distances(s, h),
            b: Block::new(),
            above: None,
            before: None,
            t,
            read_deltas: false,
            damaged: false,
        }
    }
}
impl Block {
    pub fn palette(&self, plane: usize) -> bool {
        self.mi.palette[(plane > 0) as usize] > 0
    }
    /// Width and height of the palette indices of luma or chroma. Chroma of a
    /// side of 4 samples is as wide as that of 8.
    pub fn palette_area(&self, s: &Sequence, plane: usize) -> [usize; 2] {
        let (w, h) = (self.w4 * 4, self.h4 * 4);
        if plane == 0 {
            return [w, h];
        }
        let of = |n: usize| if n < 4 { n + 2 } else { n };
        [of(w >> s.sx), of(h >> s.sy)]
    }
    pub fn new() -> Self {
        Self {
            mi: Mi::EMPTY,
            row: 0,
            col: 0,
            w4: 0,
            h4: 0,
            chroma: false,
            up: false,
            left: false,
            up_uv: false,
            left_uv: false,
            lossless: false,
            intrabc: false,
            angle: [0; 2],
            cfl: [0; 2],
            filter_intra: None,
            tx: 0,
            interintra: None,
            compound: Compound::Average,
            wedge: 0,
            wedge_sign: 0,
            mask_inverse: false,
            motion: Motion::Simple,
            warp: None,
        }
    }
}
/// Undo the interleaving of segment numbers around a prediction.
fn deinterleave(diff: usize, r: usize, max: usize) -> usize {
    let near = |diff: usize| {
        if diff & 1 != 0 {
            r + diff.div_ceil(2)
        } else {
            r - (diff >> 1)
        }
    };
    if r == 0 {
        diff
    } else if r + 1 >= max {
        max.saturating_sub(diff + 1)
    } else if 2 * r < max {
        if diff <= 2 * r { near(diff) } else { diff }
    } else if diff <= 2 * (max - r - 1) {
        near(diff)
    } else {
        max.saturating_sub(diff + 1)
    }
}
fn directional(mode: u8) -> bool {
    (V..=D67).contains(&mode)
}
fn backward(r: i8) -> bool {
    r >= BWDREF as i8
}
/// The single vector mode of each list of a compound mode.
pub fn list_mode(mode: u8, list: usize) -> u8 {
    match (mode, list) {
        (..NEAREST_NEAREST, _) => mode,
        (NEW_NEW, _) | (NEW_NEAREST | NEW_NEAR, 0) | (NEAREST_NEW | NEAR_NEW, 1) => NEW,
        (NEAREST_NEAREST, _) | (NEAREST_NEW, 0) | (NEW_NEAREST, 1) => NEAREST,
        (GLOBAL_GLOBAL, _) => GLOBAL,
        _ => NEAR,
    }
}

/// Columns and rows of restoration units in a plane.
pub fn restore_units(s: &Sequence, h: &Header, plane: usize) -> (usize, usize) {
    let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
    let shift = h.lr_shift[plane];
    let units = |n: usize| ((n + (1 << shift >> 1)) >> shift).max(1);
    (units((h.upscaled + sx) >> sx), units((h.height + sy) >> sy))
}
/// A value between two bounds coded by its distance from an earlier one.
fn near(sym: &mut Symbols, low: i32, high: i32, k: usize, r: i8) -> i8 {
    let (n, r) = (high + 1 - low, r as i32 - low);
    let v = subexp(sym, n, k);
    let v = if r << 1 <= n {
        inverse_recenter(r, v)
    } else {
        n - 1 - inverse_recenter(n - 1 - r, v)
    };
    (v + low) as i8
}
fn subexp(sym: &mut Symbols, n: i32, k: usize) -> i32 {
    let (mut i, mut mk) = (0, 0);
    loop {
        let bits = if i > 0 { k + i - 1 } else { k };
        let a = 1 << bits;
        if n <= mk + 3 * a {
            return sym.uniform((n - mk) as usize) as i32 + mk;
        }
        if sym.bit() == 0 {
            return sym.literal(bits) as i32 + mk;
        }
        i += 1;
        mk += a;
    }
}
/// Palette entries ordered by their use to the left, above left and above,
/// and the context of the next index.
fn color_context(left: Option<u8>, corner: Option<u8>, above: Option<u8>) -> ([u8; 8], usize) {
    let mut scores = [0u8; 8];
    for (v, n) in [(left, 2), (corner, 1), (above, 2)] {
        if let Some(v) = v {
            scores[v as usize & 7] += n;
        }
    }
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
    let mut hash = 0;
    for i in 0..3 {
        let mut best = i;
        for j in i + 1..8 {
            if scores[j] > scores[best] {
                best = j;
            }
        }
        scores[i..=best].rotate_right(1);
        order[i..=best].rotate_right(1);
        hash += scores[i] as usize * [1, 2, 2][i];
    }
    (order, PALETTE_COLOR_CONTEXT[hash].max(0) as usize)
}
