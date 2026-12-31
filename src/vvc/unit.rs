// Coding units, H.266 7.3.11.5, and intra prediction modes, 8.4.2 to 8.4.4.
use super::{
    cabac::*, context::*, inter::*, intra::*, motion::*, palette::*, samples::*, texture::*,
    tree::*, *,
};
/// Contexts and palette after the first tree block of a row.
pub type Saved = Option<Box<(Contexts, Predictor)>>;
/// State of decoding one slice.
pub struct Worker<'a> {
    pub c: Cabac<'a>,
    pub s: &'a Sequence,
    pub p: &'a Parameters,
    pub h: &'a Picture,
    pub sh: &'a Slice,
    pub l: &'a Layout,
    pub pic: &'a mut Canvas,
    pub side: &'a mut Side,
    pub curve: Option<&'a Curve>,
    pub scaling: Option<&'a Scaling>,
    pub refs: Targets,
    pub reader: Reader,
    pub room: Room,
    pub plan: Plan,
    /// Limits of the picture or of a subpicture on its own: left, top, right
    /// and bottom.
    pub area: [usize; 4],
    /// Number of this slice.
    pub index: u16,
    /// Shifts from luma to chroma positions.
    pub dx: usize,
    pub dy: usize,
    pub state: SliceState,
    /// Levels of all blocks of the unit, and how many places are in use.
    pub levels: Vec<i32>,
    pub used: usize,
    pub pieces: Vec<Piece>,
    pub work: Box<[transform::Block; 3]>,
}
/// Prediction history, quantizers and neighbor availability within this slice.
#[derive(Default)]
pub struct SliceState {
    /// Current tree block, and which of those around it can be used.
    pub place: (usize, usize),
    pub near: [[bool; 3]; 2],
    pub first_row: bool,
    pub alternatives: usize,
    pub crosses: [usize; 2],
    pub saved: Saved,
    pub palette: Predictor,
    /// State of the range extensions.
    pub history: [u32; 3],
    /// Motion of earlier units, the newest last.
    pub recent: Vec<Motion>,
    pub copies: Vec<Vector>,
    /// Quantiser of the last luma unit, the prediction for this group, and
    /// the difference sent for it.
    pub last_qp: i32,
    pub pred_qp: i32,
    pub delta: i32,
    pub delta_known: bool,
    pub chroma_offset: [i32; 3],
    pub chroma_known: bool,
    /// The current chroma unit may be predicted from luma.
    pub linear: bool,
    /// Factor of chroma residuals in the current block of 64 samples.
    pub factor: Option<(usize, usize, i32)>,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Stripes {
    #[default]
    None,
    Rows,
    Columns,
}
/// Part of an inter unit that has a residual.
#[derive(Clone, Copy, Debug)]
pub struct Half {
    pub vertical: bool,
    pub second: bool,
    pub quarter: bool,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Cu {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub tree: Tree,
    pub unit: Unit,
    pub id: u32,
    /// The residual has another colour space.
    pub act: bool,
    /// Accumulated residuals of luma and chroma, down instead of across.
    pub delta: [Option<bool>; 2],
    /// Matrix number, and whether it is transposed.
    pub matrix: Option<(usize, bool)>,
    pub line: usize,
    pub stripes: Stripes,
    pub mode: i32,
    pub chroma: i32,
    pub chroma_matrix: bool,
    pub half: Option<Half>,
    pub secondary: usize,
    pub select: usize,
}
impl Cu {
    pub fn has_luma(&self) -> bool {
        self.tree != Tree::Chroma
    }
    pub fn area(&self) -> [usize; 4] {
        [self.x, self.y, self.w, self.h]
    }
}
/// Memory that slices take over from each other.
pub struct Buffers {
    pub room: Room,
    pub levels: Vec<i32>,
    pub work: Box<[transform::Block; 3]>,
    pub pieces: Vec<Piece>,
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            room: Default::default(),
            levels: vec![0; 3 << 14],
            work: Box::new([[0; 4096]; 3]),
            pieces: vec![],
        }
    }
}
impl Worker<'_> {
    /// Whether a sample next to the current tree block has been decoded.
    #[inline]
    pub fn open(&self, x: isize, y: isize, tree: usize) -> bool {
        if x < 0 || y < 0 || x >= self.p.w as isize || y >= self.p.h as isize {
            return false;
        }
        let (x, y) = (x as usize, y as usize);
        let dx = ((x >> self.s.ctb) + 1).wrapping_sub(self.state.place.0);
        let dy = ((y >> self.s.ctb) + 1).wrapping_sub(self.state.place.1);
        dx < 3
            && dy < 2
            && self.state.near[dy][dx]
            && self.side.owner[tree][self.side.cell(x, y)] != Side::NONE
    }
    pub fn neighbour(&self, x: isize, y: isize, tree: usize) -> Option<Unit> {
        self.open(x, y, tree)
            .then(|| *self.side.unit(tree, self.side.cell(x as usize, y as usize)))
    }
    pub fn start_group(&mut self, x: usize, y: usize) {
        self.state.delta_known = false;
        self.state.delta = 0;
        let mask = (1 << self.s.ctb) - 1;
        let (x, y) = (x as isize, y as isize);
        let above = self.neighbour(x, y - 1, 0).map(|u| u.qp as i32);
        let row = y as usize & mask == 0;
        let first =
            row && x as usize & mask == 0 && self.l.left[self.state.place.0] == self.state.place.0;
        self.state.pred_qp = match above {
            Some(v) if first => v,
            _ => {
                let a = (x as usize & mask != 0)
                    .then(|| self.neighbour(x - 1, y, 0))
                    .flatten()
                    .map_or(self.state.last_qp, |u| u.qp as i32);
                let b = above.filter(|_| !row).unwrap_or(self.state.last_qp);
                (a + b + 1) >> 1
            }
        }
    }
    /// Quantiser of the current unit from its prediction.
    pub fn qp(&self) -> i32 {
        let low = self.s.low();
        (self.state.pred_qp + self.state.delta + 64 + 2 * low).rem_euclid(64 + low) - low
    }
    /// Quantisers of Cb, Cr and joint residuals.
    fn chroma_qp(&self, qp: i32) -> [i8; 3] {
        let low = self.s.low();
        if self.s.format == 0 {
            return [0; 3];
        }
        std::array::from_fn(|i| {
            let table = &self.s.qp_tables[i];
            let v = table[(qp.clamp(-low, 63) + 48) as usize] as i32;
            let offset = self.p.offset[i] + self.sh.offset[i] + self.state.chroma_offset[i];
            (v + offset).clamp(-low, 63) as i8
        })
    }

    fn new_unit(&self, [x, y, w, h]: [usize; 4], depth: usize, tree: Tree) -> Cu {
        let chroma = tree == Tree::Chroma;
        let cell = self.side.cell(x, y);
        Cu {
            x,
            y,
            w,
            h,
            tree,
            id: (cell + if chroma { self.side.cells } else { 0 }) as u32,
            unit: Unit {
                x: x as u16,
                y: y as u16,
                w: w.ilog2() as u8,
                h: h.ilog2() as u8,
                depth: depth as u8,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub fn unit(
        &mut self,
        [x, y, w, h]: [usize; 4],
        depth: usize,
        tree: Tree,
        mut allowed: Allowed,
    ) -> Option<()> {
        let mut u = self.new_unit([x, y, w, h], depth, tree);
        self.pieces.clear();
        if self.sh.kind == I && w.max(h) > 64 {
            allowed = Allowed::Intra;
        }
        let near = self.unit_neighbors(&u);
        let (skip, mode) = self.choose_mode(&mut u, allowed, near);
        if mode == PALETTE {
            return self.palette_unit(&mut u);
        }
        let coded = self.unit_prediction(&mut u, skip, near)?;
        self.unit_residuals(&mut u, coded)?;
        self.finish_unit(&mut u);
        self.rebuild(&u);
        self.levels[..self.used].fill(0);
        self.used = 0;
        Some(())
    }

    fn unit_neighbors(&self, u: &Cu) -> [Option<Unit>; 2] {
        let ch = (u.tree == Tree::Chroma) as usize;
        let (x, y) = (u.x, u.y);
        let (px, py) = (x as isize, y as isize);
        [
            self.neighbour(px - 1, py, ch),
            self.neighbour(px, py - 1, ch),
        ]
    }
    fn choose_mode(&mut self, u: &mut Cu, allowed: Allowed, near: [Option<Unit>; 2]) -> (bool, u8) {
        let (skip, mut mode) = self.unit_mode(u, allowed, near);
        if skip {
            u.unit.flags |= Unit::SKIP
        }
        if mode == INTRA && !skip && self.palette_allowed(u, allowed) {
            mode = PALETTE;
        }
        u.unit.mode = mode;
        (skip, mode)
    }
    fn unit_prediction(&mut self, u: &mut Cu, skip: bool, near: [Option<Unit>; 2]) -> Option<bool> {
        let mode = u.unit.mode;
        let tree = u.tree;
        let chroma = tree == Tree::Chroma;
        if mode == INTRA {
            if self.s.act && tree == Tree::Single {
                u.act = self.c.bin(ACT)
            }
            if !chroma {
                self.luma_mode(u, near)
            }
            if tree != Tree::Luma && self.s.format != 0 {
                self.chroma_mode(u)
            }
            return Some(true);
        }
        if chroma {
            return None;
        }
        let merge = self.inter_unit(u, skip)?;
        Some(!skip && (merge || self.c.bin(CODED_UNIT)))
    }
    fn unit_residuals(&mut self, u: &mut Cu, coded: bool) -> Option<()> {
        let mode = u.unit.mode;
        let (w, h, tree) = (u.w, u.h, u.tree);
        if coded {
            if mode == INTER
                && self.s.sbt
                && !u.unit.is(Unit::COMBINED)
                && w.max(h) <= 1 << self.s.max_t
            {
                self.half(u)
            }
            if self.s.act && mode != INTRA && tree == Tree::Single {
                u.act = self.c.bin(ACT)
            }
            self.residuals(u)?
        } else {
            self.no_residuals(u)
        }
        Some(())
    }
}
// Prediction mode and syntax decisions use the current unit's neighbors.
impl Worker<'_> {
    fn skip_flag(&mut self, u: &Cu, allowed: Allowed, tiny: bool, near: [Option<Unit>; 2]) -> bool {
        let small = u.w <= 64 && u.h <= 64;
        if u.tree != Tree::Chroma && (!tiny && allowed != Allowed::Intra || self.s.ibc && small) {
            let count = near.iter().flatten().filter(|u| u.is(Unit::SKIP)).count();
            self.c.bin(SKIP + count)
        } else {
            false
        }
    }
    fn signaled_intra(
        &mut self,
        near: [Option<Unit>; 2],
        skip: bool,
        allowed: Allowed,
        tiny: bool,
    ) -> bool {
        if skip || self.sh.kind == I || tiny || allowed != Allowed::All {
            return false;
        }
        let any = near.iter().flatten().any(|u| u.mode == INTRA);
        self.c.bin(MODE + any as usize)
    }
    fn unit_mode(&mut self, u: &Cu, allowed: Allowed, near: [Option<Unit>; 2]) -> (bool, u8) {
        let (w, h) = (u.w, u.h);
        let intra_slice = self.sh.kind == I;
        let tiny = w == 4 && h == 4;
        let mut skip = false;
        // Without a flag units are intra where nothing else is possible.
        let mut mode = if intra_slice || tiny || allowed == Allowed::Intra {
            INTRA
        } else {
            INTER
        };
        if !intra_slice || self.s.ibc {
            skip = self.skip_flag(u, allowed, tiny, near);
            if self.signaled_intra(near, skip, allowed, tiny) {
                mode = INTRA;
            }
            if self.copy_allowed(u, allowed, (skip, mode), near) {
                mode = COPY;
            }
        }
        (skip, mode)
    }

    fn copy_flag(&self, u: &Cu, allowed: Allowed, (skip, mode): (bool, u8), tiny: bool) -> bool {
        let small = u.w <= 64 && u.h <= 64;
        let may = if self.sh.kind == I {
            !skip
        } else {
            mode != INTRA || (tiny || allowed == Allowed::Intra) && !skip
        };
        may && small && allowed != Allowed::Inter && self.s.ibc && u.tree != Tree::Chroma
    }
    fn copy_allowed(
        &mut self,
        u: &Cu,
        allowed: Allowed,
        (skip, mode): (bool, u8),
        near: [Option<Unit>; 2],
    ) -> bool {
        let (w, h) = (u.w, u.h);
        let intra_slice = self.sh.kind == I;
        let count = |f: &dyn Fn(&Unit) -> bool| near.iter().flatten().filter(|u| f(u)).count();
        let tiny = w == 4 && h == 4;
        if self.copy_flag(u, allowed, (skip, mode), tiny) {
            self.c.bin(IBC + count(&|u| u.mode == COPY))
        } else {
            // A skipped unit that cannot be inter copies its samples.
            skip && (intra_slice || tiny || allowed == Allowed::Intra)
        }
    }
    fn palette_allowed(&mut self, u: &Cu, allowed: Allowed) -> bool {
        let (w, h) = (u.w, u.h);
        let chroma = u.tree == Tree::Chroma;
        self.s.palette
            && w <= 64
            && h <= 64
            && allowed != Allowed::Inter
            && w * h
                > if chroma {
                    16 << (self.dx + self.dy)
                } else {
                    16
                }
            && (allowed != Allowed::Intra || !chroma)
            && self.c.bin(PALETTE_FLAG)
    }
    /// Store what later units need to know.
    pub fn finish_unit(&mut self, u: &mut Cu) {
        u.unit.intra = u.mode as u8;
        if u.has_luma() {
            self.state.last_qp = self.qp();
            u.unit.qp = self.state.last_qp as i8
        } else {
            let cell = self.side.cell(u.x + u.w / 2, u.y + u.h / 2);
            u.unit.qp = self.side.unit(0, cell).qp
        }
        u.unit.chroma = self.chroma_qp(u.unit.qp as i32);
        Self::prediction_flags(u);
        if u.unit.is(Unit::SUBBLOCKS) {
            for i in (0..u.w.max(u.h)).step_by(8) {
                if i < u.w {
                    self.side.mark([u.x + i, u.y, 4, u.h], PART, 0)
                }
                if i < u.h {
                    self.side.mark([u.x, u.y + i, u.w, 4], 0, PART << 1)
                }
            }
        }
        self.side.units[u.id as usize] = u.unit;
        if u.has_luma() && matches!(u.unit.mode, INTRA | PALETTE) {
            self.store(u.area(), Motion::INTRA)
        }
    }
    fn prediction_flags(u: &mut Cu) {
        if u.matrix.is_some() {
            u.unit.flags |= Unit::MATRIX
        }
        if u.stripes != Stripes::None {
            u.unit.flags |= Unit::STRIPES
        }
        if u.delta[0].is_some() {
            u.unit.flags |= Unit::DELTA
        }
        if u.delta[1].is_some() {
            u.unit.flags |= Unit::DELTA_CHROMA
        }
    }
    /// The unit covers its cells from now on.
    pub fn cover(&mut self, u: &Cu) {
        let cols = self.side.cols;
        if u.has_luma() {
            Side::fill(&mut self.side.owner[0], cols, u.area(), u.id)
        }
        if u.tree != Tree::Luma {
            Side::fill(&mut self.side.owner[1], cols, u.area(), u.id)
        }
    }
}
mod modes;
