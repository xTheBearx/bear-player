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
    /// Levels of all blocks of the unit, and how many places are in use.
    pub levels: Vec<i32>,
    pub used: usize,
    pub pieces: Vec<Piece>,
    pub work: Box<[transform::Block; 3]>,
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
        let dx = ((x >> self.s.ctb) + 1).wrapping_sub(self.place.0);
        let dy = ((y >> self.s.ctb) + 1).wrapping_sub(self.place.1);
        dx < 3
            && dy < 2
            && self.near[dy][dx]
            && self.side.owner[tree][self.side.cell(x, y)] != Side::NONE
    }
    pub fn neighbour(&self, x: isize, y: isize, tree: usize) -> Option<Unit> {
        self.open(x, y, tree)
            .then(|| *self.side.unit(tree, self.side.cell(x as usize, y as usize)))
    }
    pub fn start_group(&mut self, x: usize, y: usize) {
        self.delta_known = false;
        self.delta = 0;
        let mask = (1 << self.s.ctb) - 1;
        let (x, y) = (x as isize, y as isize);
        let above = self.neighbour(x, y - 1, 0).map(|u| u.qp as i32);
        let row = y as usize & mask == 0;
        let first = row && x as usize & mask == 0 && self.l.left[self.place.0] == self.place.0;
        self.pred_qp = match above {
            Some(v) if first => v,
            _ => {
                let a = (x as usize & mask != 0)
                    .then(|| self.neighbour(x - 1, y, 0))
                    .flatten()
                    .map_or(self.last_qp, |u| u.qp as i32);
                let b = above.filter(|_| !row).unwrap_or(self.last_qp);
                (a + b + 1) >> 1
            }
        }
    }
    /// Quantiser of the current unit from its prediction.
    pub fn qp(&self) -> i32 {
        let low = self.s.low();
        (self.pred_qp + self.delta + 64 + 2 * low).rem_euclid(64 + low) - low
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
            let offset = self.p.offset[i] + self.sh.offset[i] + self.chroma_offset[i];
            (v + offset).clamp(-low, 63) as i8
        })
    }
    pub fn unit(
        &mut self,
        [x, y, w, h]: [usize; 4],
        depth: usize,
        tree: Tree,
        mut allowed: Allowed,
    ) -> Option<()> {
        let chroma = tree == Tree::Chroma;
        let ch = chroma as usize;
        let cell = self.side.cell(x, y);
        let mut u = Cu {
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
        };
        self.pieces.clear();
        let intra_slice = self.sh.kind == I;
        if intra_slice && w.max(h) > 64 {
            allowed = Allowed::Intra
        }
        let (px, py) = (x as isize, y as isize);
        let near = [
            self.neighbour(px - 1, py, ch),
            self.neighbour(px, py - 1, ch),
        ];
        let count = |f: &dyn Fn(&Unit) -> bool| near.iter().flatten().filter(|u| f(u)).count();
        let tiny = w == 4 && h == 4;
        let small = w <= 64 && h <= 64;
        let mut skip = false;
        // Without a flag units are intra where nothing else is possible.
        let mut mode = if intra_slice || tiny || allowed == Allowed::Intra {
            INTRA
        } else {
            INTER
        };
        if !intra_slice || self.s.ibc {
            if !chroma && (!tiny && allowed != Allowed::Intra || self.s.ibc && small) {
                skip = self.c.bin(SKIP + count(&|u| u.is(Unit::SKIP)))
            }
            if !skip && !intra_slice && !tiny && allowed == Allowed::All {
                let any = (count(&|u| u.mode == INTRA) > 0) as usize;
                if self.c.bin(MODE + any) {
                    mode = INTRA
                }
            }
            let may = if intra_slice {
                !skip
            } else {
                mode != INTRA || (tiny || allowed == Allowed::Intra) && !skip
            };
            let copy = if may && small && allowed != Allowed::Inter && self.s.ibc && !chroma {
                self.c.bin(IBC + count(&|u| u.mode == COPY))
            } else {
                // A skipped unit that cannot be inter copies its samples.
                skip && (intra_slice || tiny || allowed == Allowed::Intra)
            };
            if copy {
                mode = COPY
            }
        }
        if skip {
            u.unit.flags |= Unit::SKIP
        }
        if mode == INTRA
            && self.s.palette
            && small
            && !skip
            && allowed != Allowed::Inter
            && w * h
                > if chroma {
                    16 << (self.dx + self.dy)
                } else {
                    16
                }
            && (allowed != Allowed::Intra || !chroma)
            && self.c.bin(PALETTE_FLAG)
        {
            mode = PALETTE
        }
        u.unit.mode = mode;
        if mode == INTRA && self.s.act && tree == Tree::Single {
            u.act = self.c.bin(ACT)
        }
        let mut coded = true;
        match mode {
            PALETTE => {
                return self.palette_unit(&mut u);
            }
            INTRA => {
                if !chroma {
                    self.luma_mode(&mut u, near)
                }
                if tree != Tree::Luma && self.s.format != 0 {
                    self.chroma_mode(&mut u)
                }
            }
            _ => {
                if chroma {
                    return None;
                }
                let merge = self.inter_unit(&mut u, skip)?;
                coded = !skip && (merge || self.c.bin(CODED_UNIT))
            }
        }
        if coded {
            if mode == INTER
                && self.s.sbt
                && !u.unit.is(Unit::COMBINED)
                && w.max(h) <= 1 << self.s.max_t
            {
                self.half(&mut u)
            }
            if self.s.act && mode != INTRA && tree == Tree::Single {
                u.act = self.c.bin(ACT)
            }
            self.residuals(&mut u)?
        } else {
            self.no_residuals(&u)
        }
        self.finish_unit(&mut u);
        self.rebuild(&u);
        self.levels[..self.used].fill(0);
        self.used = 0;
        Some(())
    }
    /// Store what later units need to know.
    pub fn finish_unit(&mut self, u: &mut Cu) {
        u.unit.intra = u.mode as u8;
        if u.has_luma() {
            self.last_qp = self.qp();
            u.unit.qp = self.last_qp as i8
        } else {
            let cell = self.side.cell(u.x + u.w / 2, u.y + u.h / 2);
            u.unit.qp = self.side.unit(0, cell).qp
        }
        u.unit.chroma = self.chroma_qp(u.unit.qp as i32);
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
    fn luma_mode(&mut self, u: &mut Cu, near: [Option<Unit>; 2]) {
        let (w, h) = (u.w, u.h);
        if self.s.bdpcm && w.max(h) <= 1 << self.s.max_skip && self.c.bin(BDPCM) {
            let down = self.c.bin(BDPCM_DIR);
            u.delta[0] = Some(down);
            u.mode = if down { DOWN } else { ACROSS };
            return;
        }
        if self.s.mip {
            let context = if u.unit.w.abs_diff(u.unit.h) > 1 {
                3
            } else {
                near.iter().flatten().filter(|u| u.is(Unit::MATRIX)).count()
            };
            if self.c.bin(MIP + context) {
                let turned = self.c.bypass();
                let most = match (w, h) {
                    (4, 4) => 15,
                    (4, _) | (_, 4) | (8, 8) => 7,
                    _ => 5,
                };
                u.matrix = Some((self.c.truncated(most), turned));
                return;
            }
        }
        if self.s.mrl && u.y & ((1 << self.s.ctb) - 1) > 0 {
            u.line = self.c.unary(2, |i| MRL + i)
        }
        let most = 1 << self.s.max_t;
        if self.s.isp && u.line == 0 && w.max(h) <= most && w * h > 16 && !u.act && self.c.bin(ISP)
        {
            u.stripes = if self.c.bin(ISP_SPLIT) {
                Stripes::Columns
            } else {
                Stripes::Rows
            }
        }
        let known = u.line > 0 || self.c.bin(MPM);
        if known && u.line == 0 {
            let context = (u.stripes == Stripes::None) as usize;
            if !self.c.bin(NOT_PLANAR + context) {
                u.mode = PLANAR;
                return;
            }
        }
        let code = if known {
            self.c.count(4)
        } else {
            self.c.truncated(60)
        };
        let (x, y) = (u.x as isize, u.y as isize);
        let mode = |v: Option<Unit>| match v {
            Some(v) if v.mode == INTRA && !v.is(Unit::MATRIX) => v.intra as i32,
            _ => PLANAR,
        };
        let a = mode(self.neighbour(x - 1, y + h as isize - 1, 0));
        let inside = u.y & ((1 << self.s.ctb) - 1) > 0;
        let b = mode(
            inside
                .then(|| self.neighbour(x + w as isize - 1, y - 1, 0))
                .flatten(),
        );
        let mut list = probable(a, b);
        u.mode = if known {
            list[code]
        } else {
            list.sort_unstable();
            list.iter()
                .fold(code as i32 + 1, |m, &v| m + (m >= v) as i32)
        }
    }
    /// Luma mode that chroma follows, from the middle of the unit.
    pub fn followed(&self, u: &Cu) -> i32 {
        if u.has_luma() {
            return if u.matrix.is_some() { PLANAR } else { u.mode };
        }
        let cell = self.side.cell(u.x + u.w / 2, u.y + u.h / 2);
        let v = self.side.unit(0, cell);
        match v.mode {
            COPY | PALETTE => DC,
            _ if v.is(Unit::MATRIX) => PLANAR,
            _ => v.intra as i32,
        }
    }
    fn chroma_mode(&mut self, u: &mut Cu) {
        let full = self.s.format == 3 && u.tree == Tree::Single;
        let luma = self.followed(u);
        if u.act {
            u.chroma = luma;
            u.chroma_matrix = u.matrix.is_some();
            return;
        }
        let (w, h) = (u.w >> self.dx, u.h >> self.dy);
        if self.s.bdpcm && w.max(h) <= 1 << self.s.max_skip && self.c.bin(BDPCM_CHROMA) {
            let down = self.c.bin(BDPCM_CHROMA_DIR);
            u.delta[1] = Some(down);
            u.chroma = if down { DOWN } else { ACROSS };
            return;
        }
        if self.linear && self.c.bin(CCLM) {
            u.chroma = LINEAR + self.c.index(2, CCLM_MODE) as i32;
            return;
        } else if self.c.bin(CHROMA_MODE) {
            let mode = [PLANAR, DOWN, ACROSS, DC][self.c.raw(2) as usize];
            // A matrix leaves no mode that these could repeat.
            let same = luma == mode && !(full && u.matrix.is_some());
            u.chroma = if same { 66 } else { mode }
        } else {
            u.chroma = luma;
            if full && u.matrix.is_some() {
                u.chroma_matrix = true
            }
        }
        if self.s.format == 2 {
            u.chroma = STRETCHED[u.chroma as usize] as i32
        }
    }
    /// An inter unit may have a residual in one half or quarter only.
    fn half(&mut self, u: &mut Cu) {
        let whole = [u.h >= 8, u.w >= 8];
        let quarter = [u.h >= 16, u.w >= 16];
        if !whole[0] && !whole[1] {
            return;
        }
        if !self.c.bin(SBT + (u.w * u.h <= 256) as usize) {
            return;
        }
        let less = (quarter[0] || quarter[1]) && self.c.bin(SBT_QUAD);
        let may = if less { quarter } else { whole };
        let across = if may[0] && may[1] {
            let context = match u.w.cmp(&u.h) {
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Less => 1,
                _ => 2,
            };
            self.c.bin(SBT_HORIZONTAL + context)
        } else {
            may[0]
        };
        u.half = Some(Half {
            vertical: !across,
            second: self.c.bin(SBT_POSITION),
            quarter: less,
        })
    }
}
