// Slice data, coding tree units and the coding tree, H.266 7.3.11.
use super::{cabac::*, context::*, unit::*, *};
/// What a tree describes: everything, or luma and chroma on their own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tree {
    #[default]
    Single,
    Luma,
    Chroma,
}
/// Prediction modes that small blocks are limited to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Allowed {
    All,
    Intra,
    Inter,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Split {
    Quad,
    /// Two or three parts next to or below each other.
    Two(bool),
    Three(bool),
}
#[derive(Clone, Copy, Debug)]
struct Node {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// Quantisation groups can start here, for luma and chroma.
    groups: [bool; 2],
    subdivision: usize,
    quad: usize,
    depth: usize,
    /// Splits made necessary by the edge of the picture.
    forced: usize,
    part: usize,
    parent: Split,
    tree: Tree,
    allowed: Allowed,
    /// Chroma may be predicted from luma: known, or depends on the next split.
    linear: Option<bool>,
}
impl Worker<'_> {
    fn block_place(&self, i: usize) -> (usize, usize) {
        let a = self.sh.blocks[i] as usize;
        (a % self.l.cols, a / self.l.cols)
    }
    fn new_tile(&self, (x, y): (usize, usize), (px, py): (usize, usize)) -> bool {
        let l = self.l;
        let tile = |x: usize, y: usize| (l.left[x], l.top[y]);
        tile(x, y) != tile(px, py)
    }
    fn enter_block(&mut self, i: usize, (cx, cy): (usize, usize), top: usize, left: bool) {
        self.state.first_row = cy == top;
        self.enter(cx, cy);
        if left {
            self.state.recent.clear();
            self.state.copies.clear()
        }
        if i == 0 {
            self.start(true)
        } else {
            let (px, py) = self.block_place(i - 1);
            let new = self.new_tile((cx, cy), (px, py));
            // Every part of the slice data is one codeword.
            if new || self.s.sync && py != cy {
                self.c.restart(self.c.position());
                self.start(new)
            }
        }
    }

    fn codeword_ends(&self, i: usize, (cx, cy): (usize, usize)) -> bool {
        i + 1 == self.sh.blocks.len() || {
            let (x, y) = self.block_place(i + 1);
            self.new_tile((x, y), (cx, cy)) || self.s.sync && y != cy
        }
    }
    /// Decode all tree blocks of a slice.
    pub fn slice(&mut self) -> Option<()> {
        let sh = self.sh;
        let l = self.l;
        let top = sh.blocks[0] as usize / l.cols;
        for (i, &address) in sh.blocks.iter().enumerate() {
            let (cx, cy) = self.block_place(i);
            let left = l.left[cx] == cx;
            let address = address as usize;
            if self.pic.slice[address] != Canvas::NONE {
                // Slices never overlap.
                return None;
            }
            self.enter_block(i, (cx, cy), top, left);
            if self.tree_unit(cx, cy).is_none() || self.c.exhausted() {
                // What there is of this block is of no use.
                self.pic.slice[address] = Canvas::NONE;
                return None;
            }
            if self.s.sync && left {
                self.state.saved = Some(Box::new((self.c.contexts, self.state.palette.clone())))
            }
            let ends = self.codeword_ends(i, (cx, cy));
            if ends && !self.c.terminate() {
                return None;
            }
        }
        Some(())
    }
    /// Contexts and predictors at the start of a codeword, which begins a
    /// slice or tile or a row of one.
    fn start(&mut self, fresh: bool) {
        self.state.history = [match self.s.depth {
            12.. if self.s.persistent => 2 * (self.s.depth - 10).ilog2(),
            _ => 0,
        }; 3];
        if fresh {
            self.state.last_qp = self.sh.qp;
            self.state.pred_qp = self.sh.qp;
            self.state.delta = 0
        } else if self.state.near[0][1]
            && let Some(v) = &self.state.saved
        {
            self.c.contexts = v.0;
            self.state.palette = v.1.clone();
            return;
        }
        self.c.contexts = initial(self.kind(), self.sh.qp);
        self.state.palette = Default::default()
    }
    fn kind(&self) -> usize {
        match self.sh.kind {
            I => 0,
            B if self.sh.init => 1,
            B => 2,
            _ if self.sh.init => 2,
            _ => 1,
        }
    }
    /// Find out which neighbouring tree blocks can be used.
    fn enter(&mut self, cx: usize, cy: usize) {
        let a = cy * self.l.cols + cx;
        let tile = self.l.top[cy] * self.l.cols + self.l.left[cx];
        self.pic.slice[a] = self.index;
        self.side.tile[a] = tile as u16;
        self.state.place = (cx, cy);
        for (dy, row) in self.state.near.iter_mut().enumerate() {
            for (dx, v) in row.iter_mut().enumerate() {
                let (x, y) = ((cx + dx).wrapping_sub(1), (cy + dy).wrapping_sub(1));
                *v = x < self.l.cols
                    && y < self.l.rows
                    && !(self.s.sync && dx == 2)
                    && self.pic.slice[y * self.l.cols + x] == self.index
                    && self.side.tile[y * self.l.cols + x] == tile as u16
            }
        }
    }
    fn tree_unit(&mut self, cx: usize, cy: usize) -> Option<()> {
        let size = 1 << self.s.ctb;
        self.sao(cx, cy);
        self.filters(cx, cy);
        let root = Node {
            x: cx << self.s.ctb,
            y: cy << self.s.ctb,
            w: size,
            h: size,
            groups: [true; 2],
            subdivision: 0,
            quad: 0,
            depth: 0,
            forced: 0,
            part: 0,
            parent: Split::Quad,
            tree: Tree::Single,
            allowed: Allowed::All,
            linear: Some(true),
        };
        if self.dual() {
            self.dual_root(root)
        } else {
            self.node(root)
        }
    }
    /// Luma and chroma of this slice have trees of their own.
    pub fn dual(&self) -> bool {
        self.sh.kind == I && self.s.chroma.is_some()
    }
    fn dual_root(&mut self, n: Node) -> Option<()> {
        if n.w <= 64 {
            return self.dual_leaf(n);
        }
        self.group(&n);
        let half = n.w / 2;
        for i in 0..4 {
            let (x, y) = (n.x + i % 2 * half, n.y + i / 2 * half);
            if x < self.p.w && y < self.p.h {
                self.dual_root(Node {
                    x,
                    y,
                    w: half,
                    h: half,
                    subdivision: n.subdivision + 2,
                    quad: n.quad + 1,
                    ..n
                })?
            }
        }
        Some(())
    }
    fn dual_leaf(&mut self, n: Node) -> Option<()> {
        self.node(Node {
            groups: [true, false],
            tree: Tree::Luma,
            ..n
        })?;
        self.node(Node {
            groups: [false, true],
            tree: Tree::Chroma,
            linear: (n.w < 64).then_some(true),
            ..n
        })
    }
    /// Begin quantisation groups.
    fn group(&mut self, n: &Node) {
        let intra = (self.sh.kind != I) as usize;
        if self.p.qp_delta && n.groups[0] && n.subdivision <= self.h.qp_depth[intra] {
            self.start_group(n.x, n.y)
        }
        if self.sh.chroma_qp && n.groups[1] && n.subdivision <= self.h.chroma_qp_depth[intra] {
            self.state.chroma_known = false;
            self.state.chroma_offset = [0; 3]
        }
    }
}
mod children;
mod choices;
impl Worker<'_> {
    fn sao(&mut self, cx: usize, cy: usize) {
        let on = self.sh.sao;
        if !on[0] && !on[1] {
            return;
        }
        let a = cy * self.l.cols + cx;
        if cx != self.l.left[cx] && self.c.bin(SAO_MERGE) {
            self.side.sao[a] = self.side.sao[a - 1];
            return;
        }
        if cy != self.l.top[cy] && !self.state.first_row && self.c.bin(SAO_MERGE) {
            self.side.sao[a] = self.side.sao[a - self.l.cols];
            return;
        }
        let mut list = [Sao::default(); 3];
        let bits = self.s.depth.min(10);
        for i in 0..self.s.planes() {
            if !on[(i > 0) as usize] {
                continue;
            }
            list[i] = self.sao_plane(i, list[1], bits);
        }
        self.side.sao[a] = list
    }
    fn sao_plane(&mut self, i: usize, cb: Sao, bits: usize) -> Sao {
        let mut v = Sao::default();
        if i == 2 {
            v.kind = cb.kind
        } else if self.c.bin(SAO_TYPE) {
            v.kind = 1 + self.c.bypass() as u8
        }
        if v.kind != 0 {
            for o in &mut v.offset {
                *o = self.c.count((1 << (bits - 5)) - 1) as i16
            }
            if v.kind == 1 {
                self.band_offsets(&mut v)
            } else {
                v.offset[2] = -v.offset[2];
                v.offset[3] = -v.offset[3];
                v.start = if i == 2 {
                    cb.start
                } else {
                    self.c.raw(2) as u8
                }
            }
            for o in &mut v.offset {
                *o <<= self.s.depth - bits
            }
        }
        v
    }
    fn band_offsets(&mut self, v: &mut Sao) {
        for o in &mut v.offset {
            if *o != 0 && self.c.bypass() {
                *o = -*o
            }
        }
        v.start = self.c.raw(5) as u8
    }
    /// Choice of adaptive filters for a tree block.
    fn filters(&mut self, cx: usize, cy: usize) {
        let sh = self.sh;
        let a = cy * self.l.cols + cx;
        let near = |w: &Self| {
            [
                w.state.near[1][0].then(|| w.side.filters[a - 1]),
                w.state.near[0][1].then(|| w.side.filters[a - w.l.cols]),
            ]
        };
        let near = near(self);
        let mut v = Choice::default();
        if sh.alf.on {
            self.select_filters(&near, &mut v);
        }
        for i in 0..2 {
            if sh.alf.cross[i].is_some() {
                let n = near.iter().flatten().filter(|c| c.cross[i] != 0).count();
                let context = [ALF_CROSS, ALF_CROSS_CR][i] + n;
                v.cross[i] = self.c.index(self.state.crosses[i], context) as u8
            }
        }
        self.side.filters[a] = v
    }
    fn select_filters(&mut self, near: &[Option<Choice>; 2], v: &mut Choice) {
        let sh = self.sh;
        for i in 0..self.s.planes() {
            if !([true, sh.alf.cb, sh.alf.cr][i]) {
                continue;
            }
            let n = near.iter().flatten().filter(|c| c.on[i]).count();
            v.on[i] = self.c.bin(ALF + 3 * i + n);
            if !v.on[i] {
                continue;
            }
            if i > 0 {
                let count = self.state.alternatives.max(1);
                v.other[i - 1] = self.c.unary(count - 1, |_| ALF_ALT + i - 1) as u8;
                continue;
            }
            v.set = self.filter_set(sh.alf.luma.len());
        }
    }
    fn filter_set(&mut self, sets: usize) -> u8 {
        if sets > 0 && self.c.bin(ALF_SET) {
            16 + if sets > 1 {
                self.c.truncated(sets - 1) as u8
            } else {
                0
            }
        } else {
            self.c.truncated(15) as u8
        }
    }
}
