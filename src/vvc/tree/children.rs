//! Descend the selected coding tree in decoding order.
use super::*;
impl Worker<'_> {
    fn split_node(n: Node, split: Split, allowed: Allowed, linear: Option<bool>) -> Node {
        let tree = if allowed == Allowed::Intra && n.tree != Tree::Chroma {
            Tree::Luma
        } else {
            n.tree
        };
        Node {
            tree,
            allowed,
            linear,
            parent: split,
            ..n
        }
    }
    pub(super) fn node(&mut self, n: Node) -> Option<()> {
        let split = self.choose(&n);
        self.group(&n);
        let linear = n.linear.or(match (split, n.depth) {
            (None | Some(Split::Quad), 0) | (None | Some(Split::Two(true)), 1) => Some(true),
            (Some(Split::Two(false)), 0) => None,
            _ => Some(false),
        });
        let Some(split) = split else {
            self.state.linear = linear == Some(true) && self.linear_luma(&n);
            return self.unit([n.x, n.y, n.w, n.h], n.quad, n.tree, n.allowed);
        };
        let allowed = self.allowed(&n, split);
        let child = Self::split_node(n, split, allowed, linear);
        match split {
            Split::Quad => self.quad_children(child)?,
            Split::Two(vertical) => self.binary_children(child, vertical)?,
            Split::Three(vertical) => self.ternary_children(child, vertical)?,
        }
        if n.allowed == Allowed::All && allowed == Allowed::Intra {
            self.chroma_node(n, allowed)?;
        }
        Some(())
    }
    fn chroma_node(&mut self, n: Node, allowed: Allowed) -> Option<()> {
        // The chroma of small luma blocks stays in one piece.
        self.node(Node {
            groups: [false, n.groups[1]],
            forced: 0,
            part: 0,
            tree: Tree::Chroma,
            allowed,
            linear: Some(true),
            ..n
        })
    }
    fn allowed(&mut self, n: &Node, split: Split) -> Allowed {
        match self.limit(n, split) {
            0 => n.allowed,
            1 => Allowed::Intra,
            _ => {
                let intra = |u: &Option<Unit>| u.is_some_and(|u| u.mode == INTRA);
                let near = self.beside(n).iter().any(intra);
                if self.c.bin(NON_INTER + near as usize) {
                    Allowed::Intra
                } else {
                    Allowed::Inter
                }
            }
        }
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
    fn quad_children(&mut self, n: Node) -> Option<()> {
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
                    ..n
                })?
            }
        }
        Some(())
    }
    fn binary_crosses(&self, n: &Node, vertical: bool) -> bool {
        if vertical {
            n.x + n.w > self.p.w
        } else {
            n.y + n.h > self.p.h
        }
    }
    fn binary_children(&mut self, n: Node, vertical: bool) -> Option<()> {
        let (w, h) = if vertical {
            (n.w / 2, n.h)
        } else {
            (n.w, n.h / 2)
        };
        let crosses = self.binary_crosses(&n, vertical);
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
                    ..n
                })?
            }
        }
        Some(())
    }
    fn ternary_children(&mut self, n: Node, vertical: bool) -> Option<()> {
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
                ..n
            })?
        }
        Some(())
    }
}
