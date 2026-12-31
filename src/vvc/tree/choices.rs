//! Split eligibility and the H.266 neighbour contexts for signalling it.
use super::*;

impl Node {
    fn incompatible_shape(&self, vertical: bool) -> bool {
        self.depth > 0 && self.part == 1 && self.parent == Split::Three(vertical)
            || vertical && self.w <= 64 && self.h > 64
            || !vertical && self.w > 64 && self.h <= 64
    }
    fn crosses_boundary(
        &self,
        vertical: bool,
        (right, below): (bool, bool),
        min_qt: usize,
    ) -> bool {
        vertical && (below || right && self.h > 64)
            || !vertical && (below && self.w > 64 || right && !below)
            || right && below && self.w > 1 << min_qt
    }
}
impl Worker<'_> {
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
                || n.crosses_boundary(vertical, (right, below), l.min_qt)
                || n.incompatible_shape(vertical))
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
    pub(super) fn beside(&self, n: &Node) -> [Option<Unit>; 2] {
        let tree = (n.tree == Tree::Chroma) as usize;
        [
            self.neighbour(n.x as isize - 1, n.y as isize, tree),
            self.neighbour(n.x as isize, n.y as isize - 1, tree),
        ]
    }
    pub(super) fn choose(&mut self, n: &Node) -> Option<Split> {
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
    pub(super) fn limit(&self, n: &Node, split: Split) -> usize {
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
}
