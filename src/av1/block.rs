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
        for row in map.0.as_chunks::<64>().0.iter().take(h) {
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
        for row in map.0.as_chunks_mut::<64>().0.iter_mut().take(h) {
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
