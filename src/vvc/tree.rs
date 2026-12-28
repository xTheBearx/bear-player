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
    /// Decode all tree blocks of a slice.
    pub fn slice(&mut self) -> Option<()> {
        let sh = self.sh;
        let l = self.l;
        let last = sh.blocks.len() - 1;
        let top = sh.blocks[0] as usize / l.cols;
        let tile = |x: usize, y: usize| (l.left[x], l.top[y]);
        let place = |i: usize| {
            let a = sh.blocks[i] as usize;
            (a % l.cols, a / l.cols)
        };
        for i in 0..=last {
            let (cx, cy) = place(i);
            let left = l.left[cx] == cx;
            let address = sh.blocks[i] as usize;
            if self.pic.slice[address] != Canvas::NONE {
                // Slices never overlap.
                return None;
            }
            self.first_row = cy == top;
            self.enter(cx, cy);
            if left {
                self.recent.clear();
                self.copies.clear()
            }
            if i == 0 {
                self.start(true)
            } else {
                let (px, py) = place(i - 1);
                let new = tile(cx, cy) != tile(px, py);
                // Every part of the slice data is one codeword.
                if new || self.s.sync && py != cy {
                    self.c.restart(self.c.position());
                    self.start(new)
                }
            }
            if self.tree_unit(cx, cy).is_none() || self.c.exhausted() {
                // What there is of this block is of no use.
                self.pic.slice[address] = Canvas::NONE;
                return None;
            }
            if self.s.sync && left {
                self.saved = Some(Box::new((self.c.contexts, self.palette.clone())))
            }
            let ends = i == last || {
                let (x, y) = place(i + 1);
                tile(x, y) != tile(cx, cy) || self.s.sync && y != cy
            };
            if ends && !self.c.terminate() {
                return None;
            }
        }
        Some(())
    }
    /// Contexts and predictors at the start of a codeword, which begins a
    /// slice or tile or a row of one.
    fn start(&mut self, fresh: bool) {
        self.history = [match self.s.depth {
            12.. if self.s.persistent => 2 * (self.s.depth - 10).ilog2(),
            _ => 0,
        }; 3];
        if fresh {
            self.last_qp = self.sh.qp;
            self.pred_qp = self.sh.qp;
            self.delta = 0
        } else if self.near[0][1]
            && let Some(v) = &self.saved
        {
            self.c.contexts = v.0;
            self.palette = v.1.clone();
            return;
        }
        self.c.contexts = initial(self.kind(), self.sh.qp);
        self.palette = Default::default()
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
        self.place = (cx, cy);
        for (dy, row) in self.near.iter_mut().enumerate() {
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
            self.node(Node {
                groups: [true, false],
                tree: Tree::Luma,
                ..n
            })?;
            return self.node(Node {
                groups: [false, true],
                tree: Tree::Chroma,
                linear: (n.w < 64).then_some(true),
                ..n
            });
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
    /// Begin quantisation groups.
    fn group(&mut self, n: &Node) {
        let intra = (self.sh.kind != I) as usize;
        if self.p.qp_delta && n.groups[0] && n.subdivision <= self.h.qp_depth[intra] {
            self.start_group(n.x, n.y)
        }
        if self.sh.chroma_qp && n.groups[1] && n.subdivision <= self.h.chroma_qp_depth[intra] {
            self.chroma_known = false;
            self.chroma_offset = [0; 3]
        }
    }
    fn splits(&self, n: &Node) -> &Splits {
        match (self.sh.kind == I, n.tree) {
            (_, Tree::Chroma) if self.dual() => &self.h.chroma_splits,
            (true, _) => &self.h.intra_splits,
            _ => &self.h.inter_splits,
        }
    }
    /// Which splits are allowed: into four, and into two or three parts, each
    /// below and next to each other.
    fn choices(&self, n: &Node) -> (bool, [bool; 2], [bool; 2]) {
        let l = self.splits(n);
        let chroma = n.tree == Tree::Chroma;
        let (cw, ch) = (n.w >> self.dx, n.h >> self.dy);
        let closed = chroma && n.allowed == Allowed::Intra;
        let (right, below) = (n.x + n.w > self.p.w, n.y + n.h > self.p.h);
        let quad = n.w > 1 << l.min_qt && n.depth == 0 && !closed && !(chroma && cw <= 4);
        let most = l.depth + n.forced;
        let area = n.w * n.h;
        let two = |vertical: bool| {
            let side = if vertical { n.w } else { n.h };
            !(side <= 1 << self.s.min
                || n.w.max(n.h) > 1 << l.max_bt
                || n.depth >= most
                || closed
                || chroma && (cw * ch <= 16 || cw == 4 && vertical)
                || area == 32 && n.allowed == Allowed::Inter
                || vertical && (below || right && n.h > 64)
                || !vertical && (below && n.w > 64 || right && !below)
                || right && below && n.w > 1 << l.min_qt
                || n.depth > 0 && n.part == 1 && n.parent == Split::Three(vertical)
                || vertical && n.w <= 64 && n.h > 64
                || !vertical && n.w > 64 && n.h <= 64)
        };
        let three = |vertical: bool| {
            let side = if vertical { n.w } else { n.h };
            !(side <= 2 << self.s.min
                || n.w.max(n.h) > 64.min(1 << l.max_tt)
                || n.depth >= most
                || right
                || below
                || closed
                || chroma && (cw * ch <= 32 || cw == 8 && vertical)
                || area == 64 && n.allowed == Allowed::Inter)
        };
        (quad, [two(false), two(true)], [three(false), three(true)])
    }
    /// Sizes of the neighbours on the left and above.
    fn beside(&self, n: &Node) -> [Option<Unit>; 2] {
        let tree = (n.tree == Tree::Chroma) as usize;
        [
            self.neighbour(n.x as isize - 1, n.y as isize, tree),
            self.neighbour(n.x as isize, n.y as isize - 1, tree),
        ]
    }
    fn choose(&mut self, n: &Node) -> Option<Split> {
        let (quad, two, three) = self.choices(n);
        let count = |v: [bool; 2]| v[0] as usize + v[1] as usize;
        let others = count(two) + count(three);
        let inside = n.x + n.w <= self.p.w && n.y + n.h <= self.p.h;
        let near = self.beside(n);
        if inside {
            if others == 0 && !quad {
                return None;
            }
            let small = near[0].is_some_and(|u| 1usize << u.h < n.h) as usize
                + near[1].is_some_and(|u| 1usize << u.w < n.w) as usize;
            let set = (others + 2 * quad as usize - 1) / 2;
            if !self.c.bin(SPLIT + small + 3 * set) {
                return None;
            }
        }
        if quad && others > 0 {
            let deep = near.iter().flatten().filter(|u| u.depth as usize > n.quad);
            if self
                .c
                .bin(SPLIT_QT + deep.count() + 3 * (n.quad >= 2) as usize)
            {
                return Some(Split::Quad);
            }
        } else if quad || others == 0 {
            return Some(Split::Quad);
        }
        let across = [
            two[0] as usize + three[0] as usize,
            two[1] as usize + three[1] as usize,
        ];
        let vertical = if across[0] > 0 && across[1] > 0 {
            let context = match across[1].cmp(&across[0]) {
                std::cmp::Ordering::Greater => 4,
                std::cmp::Ordering::Less => 3,
                _ => match near {
                    [Some(left), Some(above)] => {
                        let (a, l) = (n.w >> above.w, n.h >> left.h);
                        if a == l { 0 } else { 1 + (a > l) as usize }
                    }
                    _ => 0,
                },
            };
            self.c.bin(SPLIT_VERTICAL + context)
        } else {
            across[0] == 0
        };
        let v = vertical as usize;
        let binary = if two[v] && three[v] {
            self.c.bin(SPLIT_BINARY + 2 * v + (n.depth <= 1) as usize)
        } else {
            two[v]
        };
        Some(if binary {
            Split::Two(vertical)
        } else {
            Split::Three(vertical)
        })
    }
    /// Whether small blocks limit prediction: not, to intra, or as coded.
    fn limit(&self, n: &Node, split: Split) -> usize {
        if self.dual() || n.allowed != Allowed::All || matches!(self.s.format, 0 | 3) {
            return 0;
        }
        let area = n.w * n.h;
        let two = matches!(split, Split::Two(_));
        let three = matches!(split, Split::Three(_));
        let low = self.s.format == 1;
        if area == 64 && !two || area == 32 && two {
            1
        } else if low && (area == 64 && two || area == 128 && three)
            || n.w == 8 && split == Split::Two(true)
            || n.w == 16 && split == Split::Three(true)
        {
            1 + (self.sh.kind != I) as usize
        } else {
            0
        }
    }
    fn node(&mut self, n: Node) -> Option<()> {
        let split = self.choose(&n);
        self.group(&n);
        let linear = n.linear.or(match (split, n.depth) {
            (None | Some(Split::Quad), 0) | (None | Some(Split::Two(true)), 1) => Some(true),
            (Some(Split::Two(false)), 0) => None,
            _ => Some(false),
        });
        let Some(split) = split else {
            self.linear = linear == Some(true) && self.linear_luma(&n);
            return self.unit([n.x, n.y, n.w, n.h], n.quad, n.tree, n.allowed);
        };
        let allowed = match self.limit(&n, split) {
            0 => n.allowed,
            1 => Allowed::Intra,
            _ => {
                let intra = |u: &Option<Unit>| u.is_some_and(|u| u.mode == INTRA);
                let near = self.beside(&n).iter().any(intra);
                if self.c.bin(NON_INTER + near as usize) {
                    Allowed::Intra
                } else {
                    Allowed::Inter
                }
            }
        };
        let tree = if allowed == Allowed::Intra {
            if n.tree == Tree::Chroma {
                n.tree
            } else {
                Tree::Luma
            }
        } else {
            n.tree
        };
        let child = Node {
            tree,
            allowed,
            linear,
            parent: split,
            ..n
        };
        match split {
            Split::Quad => {
                let (w, h) = (n.w / 2, n.h / 2);
                for part in 0..4 {
                    let (x, y) = (n.x + part % 2 * w, n.y + part / 2 * h);
                    if x < self.p.w && y < self.p.h {
                        self.node(Node {
                            x,
                            y,
                            w,
                            h,
                            subdivision: n.subdivision + 2,
                            quad: n.quad + 1,
                            depth: 0,
                            forced: 0,
                            part,
                            ..child
                        })?
                    }
                }
            }
            Split::Two(vertical) => {
                let (w, h) = if vertical {
                    (n.w / 2, n.h)
                } else {
                    (n.w, n.h / 2)
                };
                let crosses = if vertical {
                    n.x + n.w > self.p.w
                } else {
                    n.y + n.h > self.p.h
                };
                for part in 0..2 {
                    let (x, y) = if vertical {
                        (n.x + part * w, n.y)
                    } else {
                        (n.x, n.y + part * h)
                    };
                    if x < self.p.w && y < self.p.h {
                        self.node(Node {
                            x,
                            y,
                            w,
                            h,
                            subdivision: n.subdivision + 1,
                            depth: n.depth + 1,
                            forced: n.forced + crosses as usize,
                            part,
                            ..child
                        })?
                    }
                }
            }
            Split::Three(vertical) => {
                let intra = (self.sh.kind != I) as usize;
                let next = n.subdivision + 2;
                let groups = [
                    n.groups[0] && next <= self.h.qp_depth[intra],
                    n.groups[1] && next <= self.h.chroma_qp_depth[intra],
                ];
                let whole = if vertical { n.w } else { n.h };
                for (part, (at, size)) in [(0, 1), (1, 2), (3, 1)].into_iter().enumerate() {
                    let (at, size) = (at * whole / 4, size * whole / 4);
                    let area = if vertical {
                        [n.x + at, n.y, size, n.h]
                    } else {
                        [n.x, n.y + at, n.w, size]
                    };
                    self.node(Node {
                        x: area[0],
                        y: area[1],
                        w: area[2],
                        h: area[3],
                        groups,
                        subdivision: n.subdivision + if part == 1 { 1 } else { 2 },
                        depth: n.depth + 1,
                        part,
                        ..child
                    })?
                }
            }
        }
        if n.allowed == Allowed::All && allowed == Allowed::Intra {
            // The chroma of small luma blocks stays in one piece.
            self.node(Node {
                groups: [false, n.groups[1]],
                forced: 0,
                part: 0,
                tree: Tree::Chroma,
                allowed,
                linear: Some(true),
                ..n
            })?
        }
        Some(())
    }
    /// The luma tree of a block of 64 samples allows prediction from luma.
    fn linear_luma(&self, n: &Node) -> bool {
        if !self.s.cclm || n.tree == Tree::Luma || self.s.format == 0 {
            return false;
        }
        if n.tree == Tree::Single || !self.dual() || self.s.ctb < 6 {
            return true;
        }
        let cell = self.side.cell(n.x & !63, n.y & !63);
        let u = self.side.unit(0, cell);
        if (u.w, u.h) == (6, 6) {
            !u.is(Unit::STRIPES)
        } else {
            u.depth as usize != self.s.ctb - 6
        }
    }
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
        if cy != self.l.top[cy] && !self.first_row && self.c.bin(SAO_MERGE) {
            self.side.sao[a] = self.side.sao[a - self.l.cols];
            return;
        }
        let mut list = [Sao::default(); 3];
        let bits = self.s.depth.min(10);
        for i in 0..self.s.planes() {
            if !on[(i > 0) as usize] {
                continue;
            }
            let mut v = Sao::default();
            if i == 2 {
                v.kind = list[1].kind
            } else if self.c.bin(SAO_TYPE) {
                v.kind = 1 + self.c.bypass() as u8
            }
            if v.kind != 0 {
                for o in &mut v.offset {
                    *o = self.c.count((1 << (bits - 5)) - 1) as i16
                }
                if v.kind == 1 {
                    for o in &mut v.offset {
                        if *o != 0 && self.c.bypass() {
                            *o = -*o
                        }
                    }
                    v.start = self.c.raw(5) as u8
                } else {
                    v.offset[2] = -v.offset[2];
                    v.offset[3] = -v.offset[3];
                    v.start = if i == 2 {
                        list[1].start
                    } else {
                        self.c.raw(2) as u8
                    }
                }
                for o in &mut v.offset {
                    *o <<= self.s.depth - bits
                }
            }
            list[i] = v
        }
        self.side.sao[a] = list
    }
    /// Choice of adaptive filters for a tree block.
    fn filters(&mut self, cx: usize, cy: usize) {
        let sh = self.sh;
        let a = cy * self.l.cols + cx;
        let near = |w: &Self| {
            [
                w.near[1][0].then(|| w.side.filters[a - 1]),
                w.near[0][1].then(|| w.side.filters[a - w.l.cols]),
            ]
        };
        let near = near(self);
        let mut v = Choice::default();
        if sh.alf.on {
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
                    let count = self.alternatives.max(1);
                    v.other[i - 1] = self.c.unary(count - 1, |_| ALF_ALT + i - 1) as u8;
                    continue;
                }
                let sets = sh.alf.luma.len();
                v.set = if sets > 0 && self.c.bin(ALF_SET) {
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
        for i in 0..2 {
            if sh.alf.cross[i].is_some() {
                let n = near.iter().flatten().filter(|c| c.cross[i] != 0).count();
                let context = [ALF_CROSS, ALF_CROSS_CR][i] + n;
                v.cross[i] = self.c.index(self.crosses[i], context) as u8
            }
        }
        self.side.filters[a] = v
    }
}
