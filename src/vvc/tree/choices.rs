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
        if right && below && self.w > 1 << min_qt {
            return true;
        }
        if vertical {
            below || right && self.h > 64
        } else {
            below && self.w > 64 || right && !below
        }
    }
    fn restricted(&self, vertical: bool, (cw, ch): (usize, usize), size: usize) -> bool {
        self.tree == Tree::Chroma && (cw * ch <= 4 * size || cw == size && vertical)
    }
    fn colour_limit(&self, split: Split, low: bool, intra: bool) -> usize {
        let area = self.w * self.h;
        let two = matches!(split, Split::Two(_));
        let three = matches!(split, Split::Three(_));
        if area == 64 && !two || area == 32 && two {
            return 1;
        }
        if Self::forced_colour(area, low, two, three)
            || self.w == 8 && split == Split::Two(true)
            || self.w == 16 && split == Split::Three(true)
        {
            1 + (!intra) as usize
        } else {
            0
        }
    }
    fn forced_colour(area: usize, low: bool, two: bool, three: bool) -> bool {
        low && (area == 64 && two || area == 128 && three)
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
        let stop = n.depth >= l.depth + n.forced || closed;
        let two = |vertical: bool| {
            let side = if vertical { n.w } else { n.h };
            !(side <= 1 << self.s.min
                || n.w.max(n.h) > 1 << l.max_bt
                || stop
                || n.restricted(vertical, (cw, ch), 4)
                || n.w * n.h == 32 && n.allowed == Allowed::Inter
                || n.crosses_boundary(vertical, (right, below), l.min_qt)
                || n.incompatible_shape(vertical))
        };
        let three = |vertical: bool| {
            let side = if vertical { n.w } else { n.h };
            !(side <= 2 << self.s.min
                || n.w.max(n.h) > 64.min(1 << l.max_tt)
                || stop
                || right
                || below
                || n.restricted(vertical, (cw, ch), 8)
                || n.w * n.h == 64 && n.allowed == Allowed::Inter)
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
        if inside && !self.signal_split(n, &near, quad, others) {
            return None;
        }
        if self.quad_split(n, &near, quad, others) {
            return Some(Split::Quad);
        }
        let across = [
            two[0] as usize + three[0] as usize,
            two[1] as usize + three[1] as usize,
        ];
        let vertical = self.vertical_split(n, near, across);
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
    fn quad_split(
        &mut self,
        n: &Node,
        near: &[Option<Unit>; 2],
        quad: bool,
        others: usize,
    ) -> bool {
        if quad && others > 0 {
            let deep = near.iter().flatten().filter(|u| u.depth as usize > n.quad);
            self.c
                .bin(SPLIT_QT + deep.count() + 3 * (n.quad >= 2) as usize)
        } else {
            quad || others == 0
        }
    }

    fn signal_split(
        &mut self,
        n: &Node,
        near: &[Option<Unit>; 2],
        quad: bool,
        others: usize,
    ) -> bool {
        if others == 0 && !quad {
            return false;
        }
        let small = near[0].is_some_and(|u| 1usize << u.h < n.h) as usize
            + near[1].is_some_and(|u| 1usize << u.w < n.w) as usize;
        let set = (others + 2 * quad as usize - 1) / 2;
        self.c.bin(SPLIT + small + 3 * set)
    }
    fn vertical_split(&mut self, n: &Node, near: [Option<Unit>; 2], across: [usize; 2]) -> bool {
        if across[0] == 0 || across[1] == 0 {
            return across[0] == 0;
        }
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
    }
    /// Whether small blocks limit prediction: not, to intra, or as coded.
    pub(super) fn limit(&self, n: &Node, split: Split) -> usize {
        if self.dual() || n.allowed != Allowed::All || matches!(self.s.format, 0 | 3) {
            return 0;
        }
        n.colour_limit(split, self.s.format == 1, self.sh.kind == I)
    }
}

#[test]
fn colour_modes_follow_size_and_orientation_constraints() {
    let n = Node {
        x: 0,
        y: 0,
        w: 8,
        h: 16,
        groups: [true; 2],
        subdivision: 0,
        quad: 0,
        depth: 0,
        forced: 0,
        part: 0,
        parent: Split::Quad,
        tree: Tree::Single,
        allowed: Allowed::All,
        linear: None,
    };
    assert_eq!(n.colour_limit(Split::Two(true), false, false), 2);
    assert_eq!(n.colour_limit(Split::Two(false), false, false), 0);
    assert_eq!(n.colour_limit(Split::Three(false), true, true), 1);
    assert!(n.crosses_boundary(true, (false, true), 2));
    assert!(!n.crosses_boundary(false, (false, true), 2));
}
