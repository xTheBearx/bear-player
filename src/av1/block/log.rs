//! Recording and replaying parsed blocks, warp parameters and palettes.
use super::*;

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
    pub(super) fn add(&mut self, b: &Block) {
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
        Self::restore_record(r, h, mi, warp)
    }
    fn restore_record(r: &Record, h: &Header, mi: Mi, warp: Option<[i32; 6]>) -> Block {
        let (row, col) = (r.row as usize, r.col as usize);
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
    pub(super) fn add_palette(&mut self, colors: &[[u16; 8]], map: &ColorMap, [w, h]: [usize; 2]) {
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

#[test]
fn replay_preserves_warps_across_plain_blocks() {
    let mut log = Log::default();
    let mut block = Block::new();
    let warps = [Some([1; 6]), None, Some([-2; 6])];
    for warp in warps {
        block.warp = warp;
        log.add(&block);
    }
    let mut at = Mark::default();
    let h = Header::default();
    for expected in warps {
        let b = log.next(&mut at, &h, &[Mi::EMPTY], 1);
        assert_eq!(b.warp, expected);
    }
    assert_eq!(at.blocks, log.len());
    log.clear();
    assert_eq!(log.len(), 0);
}
