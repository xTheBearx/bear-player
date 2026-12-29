//! Tile, partition and mode information syntax (sections 5.11.1 to 5.11.33).
use super::cdf::Cdfs;
use super::header::*;
use super::inter::Scale;
use super::mvpred::{Mv, Projected, Stack};
use super::residual::{Coeffs, Unit};
use super::symbol::Symbols;
use super::tables::*;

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
/// What reconstruction needs to know of a block besides its modes.
#[derive(Clone, Copy)]
struct Record {
    row: u16,
    col: u16,
    chroma: bool,
    up: bool,
    left: bool,
    up_uv: bool,
    left_uv: bool,
    angle: [i8; 2],
    cfl: [i8; 2],
    filter_intra: Option<u8>,
    tx: u8,
    interintra: Option<u8>,
    compound: Compound,
    wedge: u8,
    wedge_sign: bool,
    mask_inverse: bool,
    motion: Motion,
    /// Whether a transformation follows in `Log::warps`.
    warp: bool,
}
/// Everything parsed from tiles that is not kept for each 4x4 block.
#[derive(Default)]
pub struct Log {
    blocks: Vec<Record>,
    warps: Vec<[i32; 6]>,
    /// Transform blocks of all blocks with a residual.
    pub units: Vec<Unit>,
    /// Coefficients that are not zero.
    pub values: Vec<i32>,
    colors: Vec<[u16; 8]>,
    indices: Vec<u8>,
}
/// A place in the log.
#[derive(Clone, Copy, Default)]
pub struct Mark {
    pub blocks: usize,
    warps: usize,
    pub units: usize,
    pub values: usize,
    colors: usize,
    indices: usize,
}
impl Log {
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.warps.clear();
        self.units.clear();
        self.values.clear();
        self.colors.clear();
        self.indices.clear();
    }
    /// Number of blocks.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }
    fn add(&mut self, b: &Block) {
        self.blocks.push(Record {
            row: b.row as u16,
            col: b.col as u16,
            chroma: b.chroma,
            up: b.up,
            left: b.left,
            up_uv: b.up_uv,
            left_uv: b.left_uv,
            angle: b.angle.map(|v| v as i8),
            cfl: b.cfl.map(|v| v as i8),
            filter_intra: b.filter_intra.map(|v| v as u8),
            tx: b.tx as u8,
            interintra: b.interintra,
            compound: b.compound,
            wedge: b.wedge as u8,
            wedge_sign: b.wedge_sign > 0,
            mask_inverse: b.mask_inverse,
            motion: b.motion,
            warp: b.warp.is_some(),
        });
        self.warps.extend(b.warp);
    }
    /// The next block, whose modes are in `mi`.
    pub fn next(&self, at: &mut Mark, h: &Header, mi: &[Mi], stride: usize) -> Block {
        let r = &self.blocks[at.blocks];
        at.blocks += 1;
        let (row, col) = (r.row as usize, r.col as usize);
        let mi = mi[row * stride + col];
        let warp = r.warp.then(|| self.warps[at.warps]);
        at.warps += r.warp as usize;
        Block {
            mi,
            row,
            col,
            w4: MI_W[mi.size as usize] as usize,
            h4: MI_H[mi.size as usize] as usize,
            chroma: r.chroma,
            up: r.up,
            left: r.left,
            up_uv: r.up_uv,
            left_uv: r.left_uv,
            lossless: h.lossless[mi.segment as usize & 7],
            intrabc: mi.inter && mi.refs[0] == 0,
            angle: r.angle.map(|v| v as i32),
            cfl: r.cfl.map(|v| v as i32),
            filter_intra: r.filter_intra.map(|v| v as usize),
            tx: r.tx as usize,
            interintra: r.interintra,
            compound: r.compound,
            wedge: r.wedge as usize,
            wedge_sign: r.wedge_sign as usize,
            mask_inverse: r.mask_inverse,
            motion: r.motion,
            warp,
        }
    }
    fn add_palette(&mut self, colors: &[[u16; 8]], map: &ColorMap, [w, h]: [usize; 2]) {
        self.colors.extend(colors);
        for row in map.0.chunks_exact(64).take(h) {
            self.indices.extend(&row[..w])
        }
    }
    pub fn next_palette(
        &self,
        at: &mut Mark,
        colors: &mut [[u16; 8]],
        map: &mut ColorMap,
        [w, h]: [usize; 2],
    ) {
        colors.copy_from_slice(&self.colors[at.colors..][..colors.len()]);
        at.colors += colors.len();
        for row in map.0.chunks_exact_mut(64).take(h) {
            row[..w].copy_from_slice(&self.indices[at.indices..][..w]);
            at.indices += w
        }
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
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        s: &'a Sequence,
        h: &'a Header,
        c: &'a mut Cursor<'d>,
        m: &'a mut Maps,
        previous_segments: Option<&'a [u8]>,
        scales: &'a [Scale; 7],
        field: &'a [Projected],
        t: &'a mut Scratch,
    ) -> Self {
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

impl Tile<'_, '_> {
    pub fn superblock(&mut self, row: usize, col: usize) -> Option<()> {
        let size = if self.s.sb128 {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        };
        let n = MI_W[size] as usize;
        self.read_deltas = self.h.delta_q_res.is_some();
        let wide = self.m.stride.div_ceil(16);
        for r in 0..n / 16 {
            self.m.cdef[(row / 16 + r) * wide + col / 16..][..n / 16].fill(-1);
        }
        self.read_restoration(row, col, n);
        self.partition(row, col, size)
    }
    /// Whether the row was fine up to here.
    pub fn intact(&self) -> bool {
        !self.damaged && self.c.sym.intact()
    }
    fn partition(&mut self, r: usize, c: usize, size: usize) -> Option<()> {
        let h = self.h;
        if r >= h.mi_rows || c >= h.mi_cols {
            return Some(());
        }
        let n = MI_W[size] as usize;
        let half = n / 2;
        let (rows, cols) = (r + half < h.mi_rows, c + half < h.mi_cols);
        let kind = if size < BLOCK_8X8 {
            0
        } else if !rows && !cols {
            3
        } else {
            let bsl = MI_WIDTH_LOG2[size];
            let up = r > self.c.area.top && MI_WIDTH_LOG2[self.at(r - 1, c).size as usize] < bsl;
            let left =
                c > self.c.area.left && MI_HEIGHT_LOG2[self.at(r, c - 1).size as usize] < bsl;
            let ctx = left as usize * 2 + up as usize;
            let d = &mut self.c.cdf;
            if rows && cols {
                match bsl {
                    1 => self.c.sym.read(&mut d.partition_w8[ctx]),
                    2 => self.c.sym.read(&mut d.partition_w16[ctx]),
                    3 => self.c.sym.read(&mut d.partition_w32[ctx]),
                    4 => self.c.sym.read(&mut d.partition_w64[ctx]),
                    _ => self.c.sym.read(&mut d.partition_w128[ctx]),
                }
            } else {
                let p: &[u16] = match bsl {
                    1 => &d.partition_w8[ctx],
                    2 => &d.partition_w16[ctx],
                    3 => &d.partition_w32[ctx],
                    4 => &d.partition_w64[ctx],
                    _ => &d.partition_w128[ctx],
                };
                // Partitions that also divide the missing direction.
                let split: &[usize] = match (cols, bsl) {
                    (true, 1) | (false, 1) => &[3],
                    (true, 5) => &[2, 3, 4, 6, 7],
                    (true, _) => &[2, 3, 4, 6, 7, 9],
                    (false, 5) => &[1, 3, 4, 5, 6],
                    (false, _) => &[1, 3, 4, 5, 6, 8],
                };
                let sum: u16 = split.iter().map(|&i| p[i] - p[i - 1]).sum();
                let split = self.c.sym.flag(&mut [32768 - sum, 32768, 0]);
                if split { 3 } else { 2 - cols as usize }
            }
        };
        let sub = PARTITION_SUBSIZE[kind][size] as usize;
        let quarters = PARTITION_SUBSIZE[3][size] as usize;
        if sub > 21 || self.s.sx == 1 && self.s.sy == 0 && SUBSAMPLED_SIZE[sub][1][0] > 21 {
            return None;
        }
        let q = half / 2;
        match kind {
            0 => self.block(r, c, sub),
            1 => {
                self.block(r, c, sub)?;
                if rows {
                    self.block(r + half, c, sub)
                } else {
                    Some(())
                }
            }
            2 => {
                self.block(r, c, sub)?;
                if cols {
                    self.block(r, c + half, sub)
                } else {
                    Some(())
                }
            }
            3 => {
                self.partition(r, c, sub)?;
                self.partition(r, c + half, sub)?;
                self.partition(r + half, c, sub)?;
                self.partition(r + half, c + half, sub)
            }
            4 => {
                self.block(r, c, quarters)?;
                self.block(r, c + half, quarters)?;
                self.block(r + half, c, sub)
            }
            5 => {
                self.block(r, c, sub)?;
                self.block(r + half, c, quarters)?;
                self.block(r + half, c + half, quarters)
            }
            6 => {
                self.block(r, c, quarters)?;
                self.block(r + half, c, quarters)?;
                self.block(r, c + half, sub)
            }
            7 => {
                self.block(r, c, sub)?;
                self.block(r, c + half, quarters)?;
                self.block(r + half, c + half, quarters)
            }
            8 => (0..4)
                .take_while(|i| r + q * i < h.mi_rows)
                .try_for_each(|i| self.block(r + q * i, c, sub)),
            _ => (0..4)
                .take_while(|i| c + q * i < h.mi_cols)
                .try_for_each(|i| self.block(r, c + q * i, sub)),
        }
    }
    fn block(&mut self, row: usize, col: usize, size: usize) -> Option<()> {
        let (w4, h4) = (MI_W[size] as usize, MI_H[size] as usize);
        let (sx, sy) = (self.s.sx, self.s.sy);
        let b = &mut self.b;
        (b.row, b.col, b.w4, b.h4) = (row, col, w4, h4);
        b.mi = Mi {
            size: size as u8,
            refs: [0, -1],
            ..Mi::EMPTY
        };
        b.chroma = !self.s.mono
            && !(h4 == 1 && sy == 1 && row & 1 == 0 || w4 == 1 && sx == 1 && col & 1 == 0);
        b.up = row > self.c.area.top;
        b.left = col > self.c.area.left;
        // Chroma of narrow blocks also covers the luma blocks before them.
        b.up_uv = b.chroma && row - (sy == 1 && h4 == 1) as usize > self.c.area.top;
        b.left_uv = b.chroma && col - (sx == 1 && w4 == 1) as usize > self.c.area.left;
        b.angle = [0; 2];
        b.filter_intra = None;
        b.interintra = None;
        b.compound = Compound::Average;
        b.motion = Motion::Simple;
        b.warp = None;
        b.intrabc = false;
        self.above = self.b.up.then(|| *self.at(row - 1, col));
        self.before = self.b.left.then(|| *self.at(row, col - 1));
        if self.h.intra {
            self.intra_frame_info();
        } else {
            self.inter_frame_info();
        }
        self.palette_tokens();
        self.block_tx_size();
        if self.b.mi.skip {
            self.reset_contexts();
        }
        self.b.mi.delta_lf = self.c.delta_lf;
        for r in row..(row + h4).min(self.h.mi_rows) {
            self.m.mi[r * self.m.stride + col..][..w4].fill(self.b.mi);
        }
        if self.h.screen {
            for p in 0..2 {
                if self.b.mi.palette[p] > 0 {
                    let colors = self.t.colors[p];
                    self.t.above.colors[p][col..col + w4].fill(colors);
                    for r in 0..h4 {
                        self.t.left.colors[p][(row + r) & 31] = colors;
                    }
                }
            }
        }
        self.t.log.add(&self.b);
        for p in 0..2 {
            if self.b.mi.palette[p] > 0 {
                let size = self.b.palette_area(self.s, p);
                let colors = [0..1, 1..3][p].clone();
                let t = &mut *self.t;
                t.log.add_palette(&t.colors[colors], &t.color_map[p], size);
            }
        }
        if !self.b.mi.skip {
            self.residual();
        }
        Some(())
    }
    fn reset_contexts(&mut self) {
        let b = &self.b;
        for plane in 0..1 + 2 * b.chroma as usize {
            let (sx, sy) = if plane > 0 {
                (self.s.sx, self.s.sy)
            } else {
                (0, 0)
            };
            let span = |at: usize, n: usize, s: usize| at >> s..(at >> s) + ((n + s) >> s);
            for v in [&mut self.t.above.level[plane], &mut self.t.above.dc[plane]] {
                v[span(b.col, b.w4, sx)].fill(0);
            }
            for v in [&mut self.t.left.level[plane], &mut self.t.left.dc[plane]] {
                v[span(b.row & 31, b.h4, sy)].fill(0);
            }
        }
    }
    fn intra_frame_info(&mut self) {
        if self.h.seg_pre_skip {
            self.intra_segment();
        }
        self.read_skip();
        if !self.h.seg_pre_skip {
            self.intra_segment();
        }
        self.b.lossless = self.h.lossless[self.b.mi.segment as usize];
        self.read_cdef();
        self.read_block_deltas();
        if self.h.intrabc && self.c.sym.flag(&mut self.c.cdf.intrabc) {
            self.b.intrabc = true;
            self.b.mi.inter = true;
            self.b.mi.filter = [3; 2];
            let stack = self.find_mv_stack();
            self.assign_mv(&stack, 0);
            return;
        }
        let ctx = |m: &Option<Mi>| INTRA_MODE_CONTEXT[m.map_or(0, |m| m.mode as usize).min(12)];
        let (a, l) = (ctx(&self.above), ctx(&self.before));
        self.b.mi.mode =
            self.c
                .sym
                .read(&mut self.c.cdf.intra_frame_y_mode[a as usize][l as usize]) as u8;
        self.intra_info();
    }
    /// Intra information following the luma mode.
    fn intra_info(&mut self) {
        let size = self.b.mi.size as usize;
        let mode = self.b.mi.mode;
        let angles = size >= BLOCK_8X8;
        if angles && directional(mode) {
            self.b.angle[0] =
                self.c
                    .sym
                    .read(&mut self.c.cdf.angle_delta[mode as usize - 1]) as i32
                    - 3;
        }
        let largest = self.b.w4.max(self.b.h4);
        if self.b.chroma {
            let cfl = if self.b.lossless {
                SUBSAMPLED_SIZE[size][self.s.sx][self.s.sy] == 0
            } else {
                largest <= 8
            };
            let uv = if cfl {
                self.c
                    .sym
                    .read(&mut self.c.cdf.uv_mode_cfl_allowed[mode as usize])
            } else {
                self.c
                    .sym
                    .read(&mut self.c.cdf.uv_mode_cfl_not_allowed[mode as usize])
            } as u8;
            self.b.mi.uv_mode = uv;
            if uv == CFL {
                let signs = self.c.sym.read(&mut self.c.cdf.cfl_sign) + 1;
                let (u, v) = (signs / 3, signs % 3);
                self.b.cfl = [0; 2];
                for (i, sign, other) in [(0, u, v), (1, v, u)] {
                    if sign > 0 {
                        let ctx = (sign - 1) * 3 + other;
                        let a = 1 + self.c.sym.read(&mut self.c.cdf.cfl_alpha[ctx]) as i32;
                        self.b.cfl[i] = if sign == 1 { -a } else { a };
                    }
                }
            }
            if angles && directional(uv) {
                self.b.angle[1] = self
                    .c
                    .sym
                    .read(&mut self.c.cdf.angle_delta[uv as usize - 1])
                    as i32
                    - 3;
            }
        }
        if angles && largest <= 16 && self.h.screen {
            self.palette_info();
        }
        if self.s.filter_intra && mode == DC && self.b.mi.palette[0] == 0 && largest <= 8 {
            if self.c.sym.flag(&mut self.c.cdf.filter_intra[size]) {
                self.b.filter_intra = Some(self.c.sym.read(&mut self.c.cdf.filter_intra_mode));
            }
        }
    }
    fn intra_segment(&mut self) {
        if self.h.seg_enabled {
            self.read_segment();
        }
    }
    fn read_segment(&mut self) {
        let b = &self.b;
        let (u, l) = (
            self.above.map(|m| m.segment),
            self.before.map(|m| m.segment),
        );
        let ul = (b.up && b.left).then(|| self.at(b.row - 1, b.col - 1).segment);
        let pred = match (u, l) {
            (None, l) => l.unwrap_or(0),
            (Some(u), None) => u,
            (Some(u), Some(l)) => {
                if ul == Some(u) {
                    u
                } else {
                    l
                }
            }
        };
        self.b.mi.segment = if self.b.mi.skip {
            pred
        } else {
            let ctx = if ul.is_none() {
                0
            } else if ul == u && ul == l {
                2
            } else {
                (ul == u || ul == l || u == l) as usize
            };
            let v = self.c.sym.read(&mut self.c.cdf.segment_id[ctx]);
            let last = self.h.last_segment;
            deinterleave(v, pred as usize, last + 1).min(last) as u8
        };
    }
    fn inter_segment(&mut self, pre_skip: bool) {
        let h = self.h;
        if !h.seg_enabled {
            return;
        }
        let b = &self.b;
        let (row, col, w4, h4) = (b.row, b.col, b.w4, b.h4);
        let predicted = self.previous_segments.map_or(0, |map| {
            let w = w4.min(h.mi_cols - col);
            (row..(row + h4).min(h.mi_rows))
                .flat_map(|r| &map[r * h.mi_cols + col..][..w])
                .fold(7, |a, &b| a.min(b))
        });
        if !h.seg_update_map {
            self.b.mi.segment = predicted;
            return;
        }
        if pre_skip && !h.seg_pre_skip {
            self.b.mi.segment = 0;
            return;
        }
        let mut known = false;
        if !pre_skip && self.b.mi.skip {
            self.read_segment();
        } else if h.seg_temporal {
            let ctx =
                self.t.left.predicted[row & 31] as usize + self.t.above.predicted[col] as usize;
            known = self.c.sym.flag(&mut self.c.cdf.segment_id_predicted[ctx]);
            if known {
                self.b.mi.segment = predicted;
            } else {
                self.read_segment();
            }
        } else {
            self.read_segment();
            return;
        }
        self.t.above.predicted[col..col + w4].fill(known);
        self.t.left.predicted[row & 31..(row & 31) + h4].fill(known);
    }
    fn feature(&self, f: usize) -> Option<i16> {
        self.h.seg[self.b.mi.segment as usize][f]
    }
    fn read_skip(&mut self) {
        self.b.mi.skip = if self.h.seg_pre_skip && self.feature(SEG_SKIP).is_some() {
            true
        } else {
            let ctx = self.above.is_some_and(|m| m.skip) as usize
                + self.before.is_some_and(|m| m.skip) as usize;
            self.c.sym.flag(&mut self.c.cdf.skip[ctx])
        };
    }
    fn read_cdef(&mut self) {
        if self.b.mi.skip || !self.h.cdef {
            return;
        }
        let wide = self.m.stride.div_ceil(16);
        let at = (self.b.row / 16) * wide + self.b.col / 16;
        if self.m.cdef[at] == -1 {
            let v = self.c.sym.literal(self.h.cdef_bits) as i8;
            for r in 0..self.b.h4.div_ceil(16) {
                for c in 0..self.b.w4.div_ceil(16) {
                    self.m.cdef[at + r * wide + c] = v;
                }
            }
        }
    }
    /// A signed change coded as a small symbol with an escape.
    fn delta(sym: &mut Symbols, cdf: &mut [u16; 5]) -> i32 {
        let mut v = sym.read(cdf) as i32;
        if v == 3 {
            let n = sym.literal(3) + 1;
            v = sym.literal(n) as i32 + (1 << n) + 1;
        }
        if v > 0 && sym.bit() == 1 { -v } else { v }
    }
    /// Quantiser and loop filter changes, read once in a superblock.
    fn read_block_deltas(&mut self) {
        let whole = if self.s.sb128 {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        };
        let read = std::mem::take(&mut self.read_deltas);
        if self.b.mi.size as usize == whole && self.b.mi.skip || !read {
            return;
        }
        let d = Self::delta(&mut self.c.sym, &mut self.c.cdf.delta_q);
        if d != 0 {
            let d = d << self.h.delta_q_res.unwrap_or(0);
            self.c.q = (self.c.q as i32 + d).clamp(1, 255) as usize;
        }
        if let Some(shift) = self.h.delta_lf_res {
            let multi = self.h.delta_lf_multi;
            let n = match (multi, self.s.mono) {
                (false, _) => 1,
                (true, true) => 2,
                (true, false) => 4,
            };
            for i in 0..n {
                let cdf = if multi {
                    &mut self.c.cdf.delta_lf_multi[i]
                } else {
                    &mut self.c.cdf.delta_lf
                };
                let d = Self::delta(&mut self.c.sym, cdf) << shift;
                self.c.delta_lf[i] = (self.c.delta_lf[i] as i32 + d).clamp(-63, 63) as i8;
            }
        }
    }
    fn above_tx_width(&self, row: usize, col: usize) -> u8 {
        if row == self.b.row {
            if !self.b.up {
                return 64 / 4;
            }
            let m = self.at(row - 1, col);
            if m.skip && m.inter {
                return MI_W[m.size as usize];
            }
        }
        1 << (TX_WIDTH_LOG2[self.m.inter_tx[(row - 1) * self.m.stride + col] as usize] - 2)
    }
    fn left_tx_height(&self, row: usize, col: usize) -> u8 {
        if col == self.b.col {
            if !self.b.left {
                return 64 / 4;
            }
            let m = self.at(row, col - 1);
            if m.skip && m.inter {
                return MI_H[m.size as usize];
            }
        }
        1 << (TX_HEIGHT_LOG2[self.m.inter_tx[row * self.m.stride + col - 1] as usize] - 2)
    }
    fn fill_inter_tx(&mut self, row: usize, col: usize, w: usize, h: usize, tx: usize) {
        for r in row..(row + h).min(self.h.mi_rows) {
            self.m.inter_tx[r * self.m.stride + col..][..w].fill(tx as u8);
        }
    }
    fn block_tx_size(&mut self) {
        let size = self.b.mi.size as usize;
        let (row, col, w4, h4) = (self.b.row, self.b.col, self.b.w4, self.b.h4);
        let largest = MAX_TX[size] as usize;
        let inter = self.b.mi.inter;
        let split = self.h.tx_select && size > 0 && !self.b.lossless;
        if split && inter && !self.b.mi.skip {
            let (w, h) = (
                1 << TX_WIDTH_LOG2[largest] >> 2,
                1 << TX_HEIGHT_LOG2[largest] >> 2,
            );
            for r in (row..row + h4).step_by(h) {
                for c in (col..col + w4).step_by(w) {
                    self.var_tx_size(r, c, largest, 0);
                }
            }
            return;
        }
        let mut tx = if self.b.lossless { 0 } else { largest };
        if split && !(self.b.mi.skip && inter) {
            let a = match self.above {
                Some(m) if m.inter => MI_W[m.size as usize],
                Some(_) => self.above_tx_width(row, col),
                None => 0,
            };
            let l = match self.before {
                Some(m) if m.inter => MI_H[m.size as usize],
                Some(_) => self.left_tx_height(row, col),
                None => 0,
            };
            let ctx = (a >= 1 << (TX_WIDTH_LOG2[largest] - 2)) as usize
                + (l >= 1 << (TX_HEIGHT_LOG2[largest] - 2)) as usize;
            let depth = match MAX_TX_DEPTH[size] {
                4 => self.c.sym.read(&mut self.c.cdf.tx_64x64[ctx]),
                3 => self.c.sym.read(&mut self.c.cdf.tx_32x32[ctx]),
                2 => self.c.sym.read(&mut self.c.cdf.tx_16x16[ctx]),
                _ => self.c.sym.read(&mut self.c.cdf.tx_8x8[ctx]),
            };
            for _ in 0..depth {
                tx = SPLIT_TX[tx] as usize;
            }
        }
        self.b.tx = tx;
        self.fill_inter_tx(row, col, w4, h4, tx);
    }
    fn var_tx_size(&mut self, row: usize, col: usize, tx: usize, depth: usize) {
        if row >= self.h.mi_rows || col >= self.h.mi_cols {
            return;
        }
        let (w, h) = (
            1usize << TX_WIDTH_LOG2[tx] >> 2,
            1usize << TX_HEIGHT_LOG2[tx] >> 2,
        );
        let split = tx != 0 && depth < 2 && {
            let above = (self.above_tx_width(row, col) as usize) < w;
            let left = (self.left_tx_height(row, col) as usize) < h;
            let largest = self.b.w4.max(self.b.h4).min(16).ilog2() as usize;
            let ctx = (TX_SQR_UP[tx] as usize != largest) as usize * 3
                + (4 - largest) * 6
                + above as usize
                + left as usize;
            self.c.sym.flag(&mut self.c.cdf.txfm_split[ctx])
        };
        if split {
            let sub = SPLIT_TX[tx] as usize;
            let (sw, sh) = (1 << TX_WIDTH_LOG2[sub] >> 2, 1 << TX_HEIGHT_LOG2[sub] >> 2);
            for r in (0..h).step_by(sh) {
                for c in (0..w).step_by(sw) {
                    self.var_tx_size(row + r, col + c, sub, depth + 1);
                }
            }
        } else {
            self.fill_inter_tx(row, col, w, h, tx);
            self.b.tx = tx;
        }
    }
    fn inter_frame_info(&mut self) {
        let h = self.h;
        self.inter_segment(true);
        if let Some(refs) = h.skip_mode
            && [SEG_SKIP, SEG_REF, SEG_GLOBALMV]
                .iter()
                .all(|&f| self.feature(f).is_none())
            && self.b.w4.min(self.b.h4) >= 2
        {
            let ctx = self.above.is_some_and(|m| m.skip_mode) as usize
                + self.before.is_some_and(|m| m.skip_mode) as usize;
            if self.c.sym.flag(&mut self.c.cdf.skip_mode[ctx]) {
                self.b.mi.skip_mode = true;
                self.b.mi.skip = true;
                self.b.mi.refs = refs.map(|v| v as i8);
            }
        }
        if !self.b.mi.skip_mode {
            self.read_skip();
        }
        if !h.seg_pre_skip {
            self.inter_segment(false);
        }
        self.b.lossless = h.lossless[self.b.mi.segment as usize];
        self.read_cdef();
        self.read_block_deltas();
        let intra = |m: &Mi| m.refs[0] <= 0;
        self.b.mi.inter = if self.b.mi.skip_mode {
            true
        } else if let Some(r) = self.feature(SEG_REF) {
            r != 0
        } else if self.feature(SEG_GLOBALMV).is_some() {
            true
        } else {
            let ctx = match (&self.above, &self.before) {
                (Some(a), Some(l)) => match (intra(a), intra(l)) {
                    (true, true) => 3,
                    (false, false) => 0,
                    _ => 1,
                },
                (Some(m), None) | (None, Some(m)) => 2 * intra(m) as usize,
                _ => 0,
            };
            self.c.sym.flag(&mut self.c.cdf.is_inter[ctx])
        };
        if self.b.mi.inter {
            self.inter_block_info();
        } else {
            let ctx = SIZE_GROUP[self.b.mi.size as usize] as usize;
            self.b.mi.mode = self.c.sym.read(&mut self.c.cdf.y_mode[ctx]) as u8;
            self.intra_info();
        }
    }
    fn inter_block_info(&mut self) {
        let h = self.h;
        if !self.b.mi.skip_mode {
            self.read_refs();
        }
        let refs = self.b.mi.refs;
        let compound = refs[1] > 0;
        let stack = self.find_mv_stack();
        let d = &mut self.c.cdf;
        let mode = if self.b.mi.skip_mode {
            NEAREST_NEAREST
        } else if self.h.seg[self.b.mi.segment as usize][SEG_SKIP].is_some()
            || self.h.seg[self.b.mi.segment as usize][SEG_GLOBALMV].is_some()
        {
            GLOBAL
        } else if compound {
            let ctx = COMPOUND_MODE_CTX_MAP[stack.ref_ctx >> 1][stack.new_ctx.min(4)] as usize;
            NEAREST_NEAREST + self.c.sym.read(&mut d.compound_mode[ctx]) as u8
        } else if !self.c.sym.flag(&mut d.new_mv[stack.new_ctx]) {
            NEW
        } else if !self.c.sym.flag(&mut d.zero_mv[stack.zero_ctx]) {
            GLOBAL
        } else if !self.c.sym.flag(&mut d.ref_mv[stack.ref_ctx]) {
            NEAREST
        } else {
            NEAR
        };
        self.b.mi.mode = mode;
        let near = matches!(mode, NEAR | NEAR_NEAR | NEAR_NEW | NEW_NEAR);
        let mut index = near as usize;
        if near || matches!(mode, NEW | NEW_NEW) {
            for i in index..index + 2 {
                if stack.count > i + 1 {
                    if !self.c.sym.flag(&mut d.drl_mode[stack.drl_ctx(i)]) {
                        index = i;
                        break;
                    }
                    index = i + 1;
                }
            }
        }
        self.assign_mv(&stack, index);
        self.interintra();
        self.motion_mode();
        self.compound_type();
        self.b.mi.filter = [h.filter; 2];
        if h.filter == SWITCHABLE {
            self.b.mi.filter = [0; 2];
            let large = self.b.w4.min(self.b.h4) >= 2;
            let kind = |i: usize| h.gm[refs[i].max(0) as usize].0;
            let needed = if self.b.mi.skip_mode || self.b.motion == Motion::Warped {
                false
            } else if large && mode == GLOBAL {
                kind(0) == 1
            } else if large && mode == GLOBAL_GLOBAL {
                kind(0) == 1 || kind(1) == 1
            } else {
                true
            };
            if needed {
                let dual = self.s.dual_filter;
                for dir in 0..1 + dual as usize {
                    let kind = |m: &Option<Mi>| match m {
                        Some(m) if m.refs.contains(&refs[0]) => m.filter[dir],
                        _ => 3,
                    };
                    let (l, a) = (kind(&self.before), kind(&self.above));
                    let ctx = if l == a {
                        l
                    } else if l == 3 {
                        a
                    } else if a == 3 {
                        l
                    } else {
                        3
                    } as usize
                        + (dir * 2 + compound as usize) * 4;
                    self.b.mi.filter[dir] =
                        self.c.sym.read(&mut self.c.cdf.interp_filter[ctx]) as u8;
                }
                if !dual {
                    self.b.mi.filter[1] = self.b.mi.filter[0];
                }
            }
        }
    }
    /// How often neighbours use each reference.
    fn ref_counts(&self) -> [u8; 8] {
        let mut n = [0; 8];
        for m in [&self.above, &self.before].into_iter().flatten() {
            for r in m.refs {
                if r > 0 {
                    n[r as usize] += 1;
                }
            }
        }
        n
    }
    fn read_refs(&mut self) {
        if let Some(r) = self.feature(SEG_REF) {
            self.b.mi.refs = [r as i8, -1];
            return;
        }
        if self.feature(SEG_SKIP).is_some() || self.feature(SEG_GLOBALMV).is_some() {
            self.b.mi.refs = [1, -1];
            return;
        }
        let n = self.ref_counts();
        // Less, equal and greater become contexts 0, 1 and 2.
        let ctx = |a: &[usize], b: &[usize]| {
            let sum = |v: &[usize]| v.iter().map(|&i| n[i]).sum::<u8>();
            (sum(a).cmp(&sum(b)) as i8 + 1) as usize
        };
        let direction = ctx(&[1, 2, 3, 4], &[5, 6, 7]);
        let last_pair = ctx(&[1, 2], &[3, 4]);
        let last = ctx(&[1], &[2]);
        let gold = ctx(&[3], &[4]);
        let back_pair = ctx(&[5, 6], &[7]);
        let back = ctx(&[5], &[6]);
        let compound = self.h.reference_select && self.b.w4.min(self.b.h4) >= 2 && {
            let c = self.comp_mode_ctx();
            self.c.sym.flag(&mut self.c.cdf.comp_mode[c])
        };
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if !compound {
            let c = &mut d.single_ref;
            let r = if sym.flag(&mut c[direction][0]) {
                if sym.flag(&mut c[back_pair][1]) {
                    7
                } else {
                    5 + sym.flag(&mut c[back][5]) as i8
                }
            } else if sym.flag(&mut c[last_pair][2]) {
                3 + sym.flag(&mut c[gold][4]) as i8
            } else {
                1 + sym.flag(&mut c[last][3]) as i8
            };
            self.b.mi.refs = [r, -1];
            return;
        }
        let kind = self.comp_ref_type_ctx();
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        self.b.mi.refs = if !sym.flag(&mut d.comp_ref_type[kind]) {
            let c = &mut d.uni_comp_ref;
            let middle = ctx(&[2], &[3, 4]);
            if sym.flag(&mut c[direction][0]) {
                [5, 7]
            } else if !sym.flag(&mut c[middle][1]) {
                [1, 2]
            } else {
                [1, 3 + sym.flag(&mut c[gold][2]) as i8]
            }
        } else {
            let c = &mut d.comp_ref;
            let a = if sym.flag(&mut c[last_pair][0]) {
                3 + sym.flag(&mut c[gold][2]) as i8
            } else {
                1 + sym.flag(&mut c[last][1]) as i8
            };
            let c = &mut d.comp_bwd_ref;
            let b = if sym.flag(&mut c[back_pair][0]) {
                7
            } else {
                5 + sym.flag(&mut c[back][1]) as i8
            };
            [a, b]
        };
    }
    fn comp_mode_ctx(&self) -> usize {
        let single = |m: &Mi| m.refs[1] <= 0;
        match (&self.above, &self.before) {
            (Some(a), Some(l)) => match (single(a), single(l)) {
                (true, true) => (backward(a.refs[0]) ^ backward(l.refs[0])) as usize,
                (true, false) => 2 + (backward(a.refs[0]) || a.refs[0] <= 0) as usize,
                (false, true) => 2 + (backward(l.refs[0]) || l.refs[0] <= 0) as usize,
                _ => 4,
            },
            (Some(m), None) | (None, Some(m)) => {
                if single(m) {
                    backward(m.refs[0]) as usize
                } else {
                    3
                }
            }
            _ => 1,
        }
    }
    fn comp_ref_type_ctx(&self) -> usize {
        let same = |a: i8, b: i8| backward(a) == backward(b);
        let both = |m: &Mi| m.refs[0] > 0 && m.refs[1] > 0;
        let uni = |m: &Mi| both(m) && same(m.refs[0], m.refs[1]);
        match (&self.above, &self.before) {
            (Some(a), Some(l)) if a.refs[0] > 0 && l.refs[0] > 0 => {
                let samedir = same(a.refs[0], l.refs[0]) as usize;
                match (both(a), both(l)) {
                    (false, false) => 1 + 2 * samedir,
                    (true, true) => match (uni(a), uni(l)) {
                        (false, false) => 0,
                        (true, true) => 3 + ((a.refs[0] == 5) == (l.refs[0] == 5)) as usize,
                        _ => 2,
                    },
                    _ => {
                        if uni(a) || uni(l) {
                            3 + samedir
                        } else {
                            1
                        }
                    }
                }
            }
            (Some(a), Some(l)) => {
                if both(a) || both(l) {
                    1 + 2 * (uni(a) || uni(l)) as usize
                } else {
                    2
                }
            }
            (Some(m), None) | (None, Some(m)) if both(m) => 4 * uni(m) as usize,
            _ => 2,
        }
    }
    fn assign_mv(&mut self, stack: &Stack, index: usize) {
        if self.b.intrabc {
            let mut pred = stack.mv[0][0];
            if pred == Mv::default() {
                pred = stack.mv[1][0];
            }
            if pred == Mv::default() {
                let n = if self.s.sb128 { 32 } else { 16 };
                if self.b.row < n + self.c.area.top {
                    pred.x = -((n * 4 + 256) as i16 * 8);
                } else {
                    pred.y = -(n as i16 * 32);
                }
            }
            self.b.mi.mv[0] = self.read_mv(pred, 1);
            return;
        }
        for i in 0..1 + (self.b.mi.refs[1] > 0) as usize {
            self.b.mi.mv[i] = match list_mode(self.b.mi.mode, i) {
                GLOBAL => stack.global[i],
                NEAREST => stack.mv[0][i],
                NEW => {
                    let at = if stack.count <= 1 { 0 } else { index };
                    self.read_mv(stack.mv[at][i], 0)
                }
                _ => stack.mv[index][i],
            };
        }
    }
    fn read_mv(&mut self, pred: Mv, ctx: usize) -> Mv {
        let joint = self.c.sym.read(&mut self.c.cdf.mv[ctx].joint);
        let mut v = [pred.y as i32, pred.x as i32];
        if joint & 2 != 0 {
            v[0] += self.mv_component(ctx, 0);
        }
        if joint & 1 != 0 {
            v[1] += self.mv_component(ctx, 1);
        }
        if v.iter().any(|v| v.abs() >= 1 << 14) {
            self.damaged = true;
            return Mv::default();
        }
        Mv {
            y: v[0] as i16,
            x: v[1] as i16,
        }
    }
    fn mv_component(&mut self, ctx: usize, comp: usize) -> i32 {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf.mv[ctx]);
        let (integer, precise) = (self.h.integer_mv, self.h.high_precision);
        let negative = sym.flag(&mut d.sign[comp]);
        let class = sym.read(&mut d.class[comp]);
        let (mut fr, mut hp) = (3, 1);
        let mag = if class == 0 {
            let bit = sym.flag(&mut d.class0_bit[comp]) as usize;
            if !integer {
                fr = sym.read(&mut d.class0_fr[comp][bit]);
            }
            if precise {
                hp = sym.flag(&mut d.class0_hp[comp]) as usize;
            }
            bit << 3
        } else {
            let mut v = 0;
            for i in 0..class {
                v |= (sym.flag(&mut d.bit[comp][i]) as usize) << i;
            }
            if !integer {
                fr = sym.read(&mut d.fr[comp]);
            }
            if precise {
                hp = sym.flag(&mut d.hp[comp]) as usize;
            }
            (2 << (class + 2)) + (v << 3)
        };
        let mag = ((mag | fr << 1 | hp) + 1) as i32;
        if negative { -mag } else { mag }
    }
    fn interintra(&mut self) {
        let size = self.b.mi.size as usize;
        if self.b.mi.skip_mode
            || !self.s.interintra
            || self.b.mi.refs[1] > 0
            || !(BLOCK_8X8..=BLOCK_32X32).contains(&size)
        {
            return;
        }
        let ctx = SIZE_GROUP[size] as usize - 1;
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if sym.flag(&mut d.inter_intra[ctx]) {
            let mode = sym.read(&mut d.inter_intra_mode[ctx]);
            self.b.interintra = Some([DC, V, H, SMOOTH][mode]);
            self.b.mi.refs[1] = 0;
            self.b.compound = Compound::Intra;
            if sym.flag(&mut d.wedge_inter_intra[size]) {
                self.b.wedge = sym.read(&mut d.wedge_index[size]);
                self.b.wedge_sign = 0;
                self.b.compound = Compound::Wedge;
            }
        }
    }
    fn motion_mode(&mut self) {
        let h = self.h;
        let b = &self.b;
        let r = b.mi.refs[0] as usize;
        let global = matches!(b.mi.mode, GLOBAL | GLOBAL_GLOBAL);
        if b.mi.skip_mode
            || !h.motion_switchable
            || b.w4.min(b.h4) < 2
            || !h.integer_mv && global && h.gm[r].0 > 1
            || b.mi.refs[1] >= 0
            || !self.overlappable()
        {
            return;
        }
        let size = b.mi.size as usize;
        let (samples, count) = self.warp_samples();
        let scaled = !self.scales[r - 1].same();
        if h.integer_mv || count == 0 || !h.warped || scaled {
            if self.c.sym.flag(&mut self.c.cdf.use_obmc[size]) {
                self.b.motion = Motion::Overlapped;
            }
            return;
        }
        match self.c.sym.read(&mut self.c.cdf.motion_mode[size]) {
            0 => {}
            1 => self.b.motion = Motion::Overlapped,
            _ => {
                self.b.motion = Motion::Warped;
                self.b.warp = super::warp::estimate(&self.b, &samples[..count]);
            }
        }
    }
    fn compound_type(&mut self) {
        self.b.mi.compound_idx = true;
        let refs = self.b.mi.refs;
        if self.b.mi.skip_mode || refs[1] <= 0 {
            return;
        }
        let size = self.b.mi.size as usize;
        let neighbours = [self.above, self.before];
        let ctx = |used: fn(&Mi) -> bool, far: usize| -> usize {
            neighbours
                .iter()
                .flatten()
                .map(|m| match m.refs {
                    [_, 1..=7] => used(m) as usize,
                    [7, _] => far,
                    _ => 0,
                })
                .sum()
        };
        let mut group = false;
        if self.s.masked {
            let ctx = ctx(|m| m.group_idx, 3).min(5);
            group = self.c.sym.flag(&mut self.c.cdf.comp_group_idx[ctx]);
        }
        self.b.mi.group_idx = group;
        if !group {
            if self.s.jnt_comp {
                let equal =
                    self.distance[refs[0] as usize].abs() == self.distance[refs[1] as usize].abs();
                let ctx = ctx(|m| m.compound_idx, 1) + equal as usize * 3;
                if !self.c.sym.flag(&mut self.c.cdf.compound_idx[ctx]) {
                    self.b.mi.compound_idx = false;
                    self.b.compound = Compound::Distance;
                }
            }
        } else if WEDGE_BITS[size] > 0 && !self.c.sym.flag(&mut self.c.cdf.compound_type[size]) {
            self.b.compound = Compound::Wedge;
            self.b.wedge = self.c.sym.read(&mut self.c.cdf.wedge_index[size]);
            self.b.wedge_sign = self.c.sym.bit();
        } else {
            self.b.compound = Compound::Difference;
            self.b.mask_inverse = self.c.sym.bit() == 1;
        }
    }
    /// Colours of the neighbouring palettes in ascending order.
    fn palette_cache(&self, plane: usize) -> ([u16; 16], usize) {
        let b = &self.b;
        let mut out = [0; 16];
        let mut n = 0;
        let mut add = |m: &Mi, colors: &[u16; 8]| {
            let k = m.palette[plane] as usize;
            out[n..n + k].copy_from_slice(&colors[..k]);
            n += k;
        };
        if let Some(m) = &self.above
            && b.row % 16 != 0
        {
            add(m, &self.t.above.colors[plane][b.col]);
        }
        if let Some(m) = &self.before {
            add(m, &self.t.left.colors[plane][b.row & 31]);
        }
        out[..n].sort_unstable();
        let mut kept = 0;
        for i in 0..n {
            if kept == 0 || out[kept - 1] != out[i] {
                out[kept] = out[i];
                kept += 1;
            }
        }
        (out, kept)
    }
    fn palette_info(&mut self) {
        let size = self.b.mi.size as usize;
        let ctx = (MI_WIDTH_LOG2[size] + MI_HEIGHT_LOG2[size]) as usize - 2;
        if self.b.mi.mode == DC {
            let used = |m: &Option<Mi>| m.is_some_and(|m| m.palette[0] > 0) as usize;
            let c = used(&self.above) + used(&self.before);
            if self.c.sym.flag(&mut self.c.cdf.palette_y_mode[ctx][c]) {
                let n = self.c.sym.read(&mut self.c.cdf.palette_y_size[ctx]) + 2;
                self.b.mi.palette[0] = n as u8;
                self.palette_colors(0, n);
            }
        }
        if self.b.chroma && self.b.mi.uv_mode == DC {
            let c = (self.b.mi.palette[0] > 0) as usize;
            if self.c.sym.flag(&mut self.c.cdf.palette_uv_mode[c]) {
                let n = self.c.sym.read(&mut self.c.cdf.palette_uv_size[ctx]) + 2;
                self.b.mi.palette[1] = n as u8;
                self.palette_colors(1, n);
                self.palette_v(n);
            }
        }
    }
    fn palette_colors(&mut self, plane: usize, n: usize) {
        let (cache, cached) = self.palette_cache(plane);
        let depth = self.s.depth;
        let sym = &mut self.c.sym;
        let colors = &mut self.t.colors[plane];
        let mut i = 0;
        for &v in &cache[..cached] {
            if i == n {
                break;
            }
            if sym.bit() == 1 {
                colors[i] = v;
                i += 1;
            }
        }
        if i < n {
            colors[i] = sym.literal(depth) as u16;
            i += 1;
        }
        if i < n {
            let mut bits = depth - 3 + sym.literal(2);
            // Luma colours always differ.
            let least = 1 - plane;
            while i < n {
                let v = colors[i - 1] as usize + sym.literal(bits) + least;
                colors[i] = v.min((1 << depth) - 1) as u16;
                let range = (1 << depth) - colors[i] as usize - least;
                bits = bits.min(range.max(1).next_power_of_two().ilog2() as usize);
                i += 1;
            }
        }
        colors[..n].sort_unstable();
    }
    fn palette_v(&mut self, n: usize) {
        let depth = self.s.depth;
        let sym = &mut self.c.sym;
        let colors = &mut self.t.colors[2];
        if sym.bit() == 0 {
            for v in &mut colors[..n] {
                *v = sym.literal(depth) as u16;
            }
            return;
        }
        let bits = depth - 4 + sym.literal(2);
        let mut v = sym.literal(depth) as i32;
        colors[0] = v as u16;
        for c in &mut colors[1..n] {
            let mut d = sym.literal(bits) as i32;
            if d != 0 && sym.bit() == 1 {
                d = -d;
            }
            v = (v + d) & ((1 << depth) - 1);
            *c = v as u16;
        }
    }
    fn palette_tokens(&mut self) {
        let [ny, nuv] = self.b.mi.palette.map(|n| n as usize);
        let b = &self.b;
        let (w, h) = (b.w4 * 4, b.h4 * 4);
        let on_w = w.min((self.h.mi_cols - b.col) * 4);
        let on_h = h.min((self.h.mi_rows - b.row) * 4);
        if ny > 0 {
            self.color_indices(0, ny, [w, h], [on_w, on_h]);
        }
        if nuv > 0 {
            let (sx, sy) = (self.s.sx, self.s.sy);
            // Chroma of a side of 4 samples is as wide as that of 8.
            let wide = if w >> sx < 4 { 2 } else { 0 };
            let high = if h >> sy < 4 { 2 } else { 0 };
            self.color_indices(
                1,
                nuv,
                [(w >> sx) + wide, (h >> sy) + high],
                [(on_w >> sx) + wide, (on_h >> sy) + high],
            );
        }
    }
    fn color_indices(
        &mut self,
        plane: usize,
        n: usize,
        [w, h]: [usize; 2],
        [on_w, on_h]: [usize; 2],
    ) {
        let map = &mut self.t.color_map[plane].0;
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        map[0] = sym.uniform(n) as u8;
        macro_rules! read {
            ($ctx:expr, $($n:literal $y:ident $uv:ident)*) => {
                match n {
                    $($n => sym.read(if plane == 0 { &mut d.$y[$ctx] } else { &mut d.$uv[$ctx] }),)*
                    _ => 0,
                }
            };
        }
        for i in 1..on_w + on_h - 1 {
            for x in ((i + 1).saturating_sub(on_h)..=i.min(on_w - 1)).rev() {
                let y = i - x;
                let at = y * 64 + x;
                let (order, ctx) = color_context(
                    (x > 0).then(|| map[at - 1]),
                    (x > 0 && y > 0).then(|| map[at - 65]),
                    (y > 0).then(|| map[at - 64]),
                );
                let v = read!(ctx,
                    2 palette_size_2_y_color palette_size_2_uv_color
                    3 palette_size_3_y_color palette_size_3_uv_color
                    4 palette_size_4_y_color palette_size_4_uv_color
                    5 palette_size_5_y_color palette_size_5_uv_color
                    6 palette_size_6_y_color palette_size_6_uv_color
                    7 palette_size_7_y_color palette_size_7_uv_color
                    8 palette_size_8_y_color palette_size_8_uv_color);
                map[at] = order[v];
            }
        }
        for row in map.chunks_exact_mut(64).take(on_h) {
            let last = row[on_w - 1];
            row[on_w..w].fill(last);
        }
        for y in on_h..h {
            map.copy_within((on_h - 1) * 64..(on_h - 1) * 64 + w, y * 64);
        }
    }
    fn read_restoration(&mut self, r: usize, c: usize, n: usize) {
        let h = self.h;
        if h.intrabc {
            return;
        }
        for plane in 0..self.s.planes() {
            if h.lr_type[plane] == NONE {
                continue;
            }
            let (sx, sy) = if plane > 0 {
                (self.s.sx, self.s.sy)
            } else {
                (0, 0)
            };
            let shift = h.lr_shift[plane];
            let (cols, rows) = restore_units(self.s, h, plane);
            let units = |at: usize, s: usize| (at * (4 >> s)).div_ceil(1 << shift);
            let across = |at: usize| {
                if h.denom == 8 {
                    units(at, sx)
                } else {
                    (at * (4 >> sx) * h.denom).div_ceil(8 << shift)
                }
            };
            for y in units(r, sy)..units(r + n, sy).min(rows) {
                for x in across(c)..across(c + n).min(cols) {
                    let unit = self.read_unit(plane);
                    self.m.restore[plane][y * cols + x] = unit;
                }
            }
        }
    }
    fn read_unit(&mut self, plane: usize) -> Restore {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let kind = match self.h.lr_type[plane] {
            WIENER => WIENER * sym.flag(&mut d.use_wiener) as u8,
            SELF_GUIDED => SELF_GUIDED * sym.flag(&mut d.use_sgrproj) as u8,
            _ => sym.read(&mut d.restoration_type) as u8,
        };
        let mut unit = Restore {
            kind,
            ..Restore::default()
        };
        if kind == WIENER {
            for pass in 0..2 {
                for j in (plane > 0) as usize..3 {
                    let (low, high) = [(-5, 10), (-23, 8), (-17, 46)][j];
                    let v = &mut self.c.lr_wiener[plane][pass][j];
                    *v = near(sym, low, high, j + 1, *v);
                    unit.wiener[pass][j] = *v;
                }
            }
        } else if kind == SELF_GUIDED {
            let set = sym.literal(4);
            unit.set = set as u8;
            let w = &mut self.c.lr_weights[plane];
            w[0] = if SGR_PARAMS[set][0] > 0 {
                near(sym, -96, 31, 4, w[0])
            } else {
                0
            };
            w[1] = if SGR_PARAMS[set][2] > 0 {
                near(sym, -32, 95, 4, w[1])
            } else {
                (128 - w[0] as i32).clamp(-32, 95) as i8
            };
            unit.weights = *w;
        }
        unit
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
