// Pictures and the side information of the picture being decoded.
use super::{aps::*, motion::*, params::*};
use std::sync::Arc;
#[derive(Clone, Default)]
pub struct Plane {
    pub data: Vec<u16>,
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}
/// What later stages and later pictures need to know about a slice.
#[derive(Clone, Default)]
pub struct SliceInfo {
    pub deblock: Deblock,
    /// Its samples are mapped until the loop filters start.
    pub mapped: bool,
    pub kind: usize,
    /// Count and long-term mark of every reference picture.
    pub refs: [[(i32, bool); 15]; 2],
    pub luma: Vec<Arc<Filters>>,
    pub chroma: Option<Arc<Filters>>,
    pub cross: [Option<Arc<Filters>>; 2],
}
/// A picture with what is needed to refer to it. Cells are 4x4 luma samples.
#[derive(Clone, Default)]
pub struct Canvas {
    pub planes: Vec<Plane>,
    pub poc: i32,
    pub depth: usize,
    pub cols: usize,
    pub ctbs: usize,
    pub ctb: usize,
    pub motion: Vec<Motion>,
    /// Slice of every tree block.
    pub slice: Vec<u16>,
    pub slices: Vec<SliceInfo>,
    /// Scaling window: left, top, width and height.
    pub window: [i32; 4],
    /// Subpicture layout, to pad references at the same edges.
    pub subpictures: Vec<Subpicture>,
}
impl Canvas {
    pub const NONE: u16 = u16::MAX;
    fn allocate(count: usize, cells: usize, size: impl Fn(usize) -> (usize, usize)) -> Self {
        Self {
            planes: (0..count)
                .map(|i| {
                    let (w, h) = size(i);
                    Plane {
                        data: vec![0; w * h],
                        stride: w,
                        w,
                        h,
                    }
                })
                .collect(),
            motion: vec![Motion::INTRA; cells],
            ..Self::default()
        }
    }
    fn storage(s: &Sequence, p: &Parameters, old: Option<Self>, cells: usize) -> Self {
        let (dx, dy) = s.sub();
        let count = s.planes();
        let size = |i: usize| {
            if i == 0 {
                (p.w, p.h)
            } else {
                (p.w >> dx, p.h >> dy)
            }
        };
        // Every cell is written before it is read, except the block tables.
        match old {
            Some(c)
                if c.planes.len() == count
                    && (0..count).all(|i| (c.planes[i].w, c.planes[i].h) == size(i)) =>
            {
                c
            }
            _ => Self::allocate(count, cells, size),
        }
    }
    pub fn new(s: &Sequence, p: &Parameters, old: Option<Self>) -> Self {
        let cols = p.w.div_ceil(4);
        let cells = cols * p.h.div_ceil(4);
        let ctbs = p.w.div_ceil(1 << s.ctb);
        let blocks = ctbs * p.h.div_ceil(1 << s.ctb);
        let mut c = Self::storage(s, p, old, cells);
        c.depth = s.depth;
        c.cols = cols;
        c.ctbs = ctbs;
        c.ctb = s.ctb;
        c.slice.clear();
        c.slice.resize(blocks, Self::NONE);
        c.slices.clear();
        c.window = p.frame(s).unwrap_or([0, 0, p.w as i32, p.h as i32]);
        c.subpictures.clone_from(&s.subpictures);
        c
    }
    #[inline(always)]
    pub fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    /// Whether another picture has the same size and format.
    pub fn fits(&self, o: &Self) -> bool {
        let size = |c: &Self| (c.planes.len(), c.planes[0].w, c.planes[0].h);
        size(self) == size(o)
            && self.planes[self.planes.len() - 1].data.len()
                == o.planes[o.planes.len() - 1].data.len()
            && self.ctb == o.ctb
    }
}
/// Prediction modes of coding units.
pub const INTRA: u8 = 0;
pub const INTER: u8 = 1;
pub const COPY: u8 = 2;
pub const PALETTE: u8 = 3;
/// What neighbours and the loop filters need to know about a coding unit.
#[derive(Clone, Copy, Default, Debug)]
pub struct Unit {
    pub x: u16,
    pub y: u16,
    /// Binary logarithms of the size in luma samples.
    pub w: u8,
    pub h: u8,
    pub mode: u8,
    pub depth: u8,
    pub flags: u16,
    /// Luma prediction mode.
    pub intra: u8,
    pub qp: i8,
    /// Quantisers of Cb, Cr and joint residuals without the depth offset.
    pub chroma: [i8; 3],
}
impl Unit {
    pub const SKIP: u16 = 1;
    /// Motion varies inside the unit.
    pub const SUBBLOCKS: u16 = 2;
    pub const AFFINE: u16 = 4;
    /// Six instead of four parameters.
    pub const SIX: u16 = 8;
    pub const MATRIX: u16 = 16;
    pub const COMBINED: u16 = 32;
    /// The residual is predicted, in luma and in chroma.
    pub const DELTA: u16 = 64;
    pub const DELTA_CHROMA: u16 = 128;
    /// Luma is predicted in stripes.
    pub const STRIPES: u16 = 256;
    pub fn is(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}
/// Transform block that covers a cell: logarithms of its sides and what is
/// coded.
pub const HAS: u16 = 256;
pub const HAS_CR: u16 = 512;
pub const HAS_JOINT: u16 = 1024;
/// Edges of blocks on the left of a cell. The next bit is for its top.
pub const LEFT: u8 = 1;
pub const LEFT_CHROMA: u8 = 16;
/// The same inside of a unit with several vectors.
pub const PART: u8 = 4;
#[derive(Clone, Copy, Default, Debug)]
pub struct Sao {
    /// Zero off, one band, two edge.
    pub kind: u8,
    /// First band or edge direction.
    pub start: u8,
    pub offset: [i16; 4],
}
/// Adaptive loop filters of a tree block.
#[derive(Clone, Copy, Default, Debug)]
pub struct Choice {
    pub on: [bool; 3],
    pub set: u8,
    pub other: [u8; 2],
    pub cross: [u8; 2],
}
/// Tables that only the picture being decoded needs.
#[derive(Default)]
pub struct Side {
    pub cols: usize,
    pub cells: usize,
    /// Coding unit that covers a cell in luma and in chroma, or `NONE`.
    pub owner: [Vec<u32>; 2],
    /// Coding units at the place of their first cell. Those with only chroma
    /// follow in the second half.
    pub units: Vec<Unit>,
    pub blocks: [Vec<u16>; 2],
    pub edges: Vec<u8>,
    /// Control points of affine units, by the 8x8 block of their first cell.
    pub control: Vec<[[Vector; 3]; 2]>,
    /// Vectors that decoding refined, which later pictures may take over.
    pub refined: Vec<([usize; 4], [Vector; 2])>,
    pub sao: Vec<[Sao; 3]>,
    pub filters: Vec<Choice>,
    pub tile: Vec<u16>,
}
impl Side {
    pub const NONE: u32 = u32::MAX;
    pub fn begin(&mut self, w: usize, h: usize, blocks: usize) {
        self.cols = w.div_ceil(4);
        self.cells = self.cols * h.div_ceil(4);
        for v in &mut self.owner {
            v.clear();
            v.resize(self.cells, Self::NONE)
        }
        self.units.resize(2 * self.cells, Unit::default());
        for v in &mut self.blocks {
            v.resize(self.cells, 0)
        }
        self.edges.clear();
        self.edges.resize(self.cells, 0);
        self.control
            .resize(w.div_ceil(8) * h.div_ceil(8), Default::default());
        self.refined.clear();
        self.sao.clear();
        self.sao.resize(blocks, Default::default());
        self.filters.clear();
        self.filters.resize(blocks, Default::default());
        self.tile.clear();
        self.tile.resize(blocks, 0)
    }
    #[inline(always)]
    pub fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    #[inline(always)]
    pub fn block(&self, x: usize, y: usize) -> usize {
        y / 8 * self.cols.div_ceil(2) + x / 8
    }
    #[inline(always)]
    pub fn unit(&self, tree: usize, cell: usize) -> &Unit {
        &self.units[self.owner[tree][cell] as usize]
    }
    /// Set a value for all cells of a block.
    pub fn fill<T: Copy>(list: &mut [T], cols: usize, area: [usize; 4], v: T) {
        let [x, y, w, h] = area;
        let start = y / 4 * cols + x / 4;
        let (w, h) = (w.div_ceil(4), h.div_ceil(4));
        for row in list[start..].chunks_mut(cols).take(h) {
            row[..w].fill(v)
        }
    }
    /// Mark the left and top edges of a block.
    pub fn mark(&mut self, area: [usize; 4], left: u8, top: u8) {
        let [x, y, w, h] = area;
        let start = self.cell(x, y);
        for row in self.edges[start..]
            .chunks_mut(self.cols)
            .take(h.div_ceil(4))
        {
            row[0] |= left
        }
        for v in &mut self.edges[start..start + w.div_ceil(4)] {
            *v |= top
        }
    }
}
