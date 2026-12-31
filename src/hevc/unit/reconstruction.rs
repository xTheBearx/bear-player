// Walk the HEVC transform tree and reconstruct luma before its chroma planes.
use super::*;

/// Coded block flags, with up to two vertical blocks per chroma component.
type Flags = [[bool; 2]; 2];

#[derive(Clone, Copy)]
pub(super) struct Node {
    x: usize,
    y: usize,
    l: usize,
    d: usize,
    index: usize,
    part: usize,
    base: (usize, usize),
}

impl Node {
    pub(super) fn root(x: usize, y: usize, l: usize) -> Self {
        Self {
            x,
            y,
            l,
            d: 0,
            index: 0,
            part: 0,
            base: (x, y),
        }
    }

    // Keep the first split's prediction partition through all deeper levels.
    pub(super) fn child(self, index: usize) -> Self {
        let half = 1 << (self.l - 1);
        Self {
            x: self.x + index % 2 * half,
            y: self.y + index / 2 * half,
            l: self.l - 1,
            d: self.d + 1,
            index,
            part: if self.d == 0 { index } else { self.part },
            base: (self.x, self.y),
        }
    }

    fn chroma(&self, format: usize) -> Option<((usize, usize), usize)> {
        match format {
            0 => None,
            3 => Some(((self.x, self.y), self.l)),
            _ if self.l > 2 => Some(((self.x, self.y), self.l - 1)),
            _ if self.index == 3 => Some((self.base, 2)),
            _ => None,
        }
    }
}

struct Component {
    at: (usize, usize),
    luma: (usize, usize),
    l: usize,
    c: usize,
    coded: bool,
    mode: usize,
    weight: i32,
}

fn scan_order(inter: bool, l: usize, (c, format): (usize, usize), mode: usize) -> usize {
    if !inter && (l == 2 || l == 3 && (c == 0 || format == 3)) {
        match mode {
            6..=14 => 2,
            22..=30 => 1,
            _ => 0,
        }
    } else {
        0
    }
}

impl Worker<'_> {
    pub(super) fn transforms(&mut self, node: Node, mut flags: Flags) -> Option<()> {
        if self.read_split(node.l, node.d, &mut flags) {
            for i in 0..4 {
                self.transforms(node.child(i), flags)?
            }
            return Some(());
        }
        let luma = self.luma_transform(node, flags)?;
        self.chroma_transforms(node, flags, luma)
    }
    fn luma_transform(&mut self, node: Node, flags: Flags) -> Option<bool> {
        let Node {
            x, y, l, d, part, ..
        } = node;
        let any = flags.as_flattened().contains(&true);
        let luma = if !self.state.inter || d != 0 || any {
            self.r.bin(LUMA + usize::from(d == 0))
        } else {
            true
        };
        let n = 1 << l;
        self.pic.mark([x, y, n, n], Canvas::UNITS);
        if luma {
            self.pic.fill(x, y, n, |c, i| c.info[i] |= Canvas::CODED)
        }
        if luma || any {
            self.transform_qp(any)?;
        }
        let mode = self.state.modes[if self.state.small { part } else { 0 }];
        self.component(Component {
            at: (x, y),
            luma: (x, y),
            l,
            c: 0,
            coded: luma,
            mode,
            weight: 0,
        })?;
        Some(luma)
    }
    fn read_split(&mut self, l: usize, d: usize, flags: &mut Flags) -> bool {
        let split = self.transform_split(l, d);
        self.chroma_flags((l, d), flags, split);
        split
    }
    fn transform_split(&mut self, l: usize, d: usize) -> bool {
        let s = self.s;
        let small_root = self.state.small && d == 0;
        if l <= s.max_t && l > s.min_t && d < self.state.depth && !small_root {
            self.r.bin(TSPLIT + 5 - l)
        } else {
            l > s.max_t || small_root || self.state.split && d == 0
        }
    }
    fn chroma_flags(&mut self, (l, d): (usize, usize), flags: &mut Flags, split: bool) {
        let s = self.s;
        if s.format == 0 {
            *flags = [[false; 2]; 2]
        } else if l > 2 || s.format == 3 {
            for f in flags {
                if !f.contains(&true) {
                    continue;
                }
                let context = if d == 4 { DEEP } else { CHROMA + d };
                f[0] = self.r.bin(context);
                f[1] = s.format == 2 && (!split || l == 3) && self.r.bin(context)
            }
        }
    }
    fn transform_qp(&mut self, any: bool) -> Option<()> {
        if self.p.qdepth.is_some() && !self.state.delta {
            self.qp_delta()?
        }
        if self.h.chroma_offsets && any && !self.state.lossless && !self.state.offset {
            let mut offsets = [0; 2];
            if self.r.bin(UVQP) {
                let mut i = 0;
                while i + 1 < self.p.chroma_list.len() && self.r.bin(UVQPI) {
                    i += 1
                }
                offsets = self.p.chroma_list[i]
            }
            self.state.offsets = offsets;
            self.state.offset = true
        }
        Some(())
    }
    fn chroma_transforms(&mut self, node: Node, flags: Flags, luma: bool) -> Option<()> {
        let s = self.s;
        let Some((at, size)) = node.chroma(s.format) else {
            return Some(());
        };
        let part = node.part;
        let (dx, dy) = s.sub();
        let mode = self.state.chroma[part];
        let cross = self.p.cross && luma && (self.state.inter || self.state.derived[part]);
        for c in 1..3 {
            let weight = self.cross_weight(cross, c);
            let blocks = if s.format == 2 { 2 } else { 1 };
            for (i, &coded) in flags[c - 1][..blocks].iter().enumerate() {
                let (cx, cy) = (at.0 / dx, at.1 / dy + (i << size));
                self.component(Component {
                    at: (cx, cy),
                    luma: (at.0, at.1 + ((i << size) * dy)),
                    l: size,
                    c,
                    coded,
                    mode,
                    weight,
                })?
            }
        }
        Some(())
    }
    fn cross_weight(&mut self, cross: bool, c: usize) -> i32 {
        let mut weight = 0;
        if cross {
            let mut n = 0;
            while n < 4 && self.r.bin(RES + 4 * (c - 1) + n) {
                n += 1
            }
            if n > 0 {
                weight = 1 << (n - 1);
                if self.r.bin(RESSIGN + c - 1) {
                    weight = -weight
                }
            }
        }
        weight
    }
}

impl Worker<'_> {
    fn neighbours(
        &self,
        (lx, ly): (usize, usize),
        (n, unit): (usize, usize),
        (dx, dy): (usize, usize),
    ) -> [bool; 65] {
        let s = self.s;
        let side = 2 * n / unit;
        let mut known = [false; 65];
        let (nx, ny) = (lx as isize, ly as isize);
        let (w, h) = ((n * dx) as isize, (n * dy) as isize);
        let left = self.known(lx, ly, nx - 1, ny);
        let above = self.known(lx, ly, nx, ny - 1);
        let corner = self.known(lx, ly, nx - 1, ny - 1);
        let below = self.known(lx, ly, nx - 1, ny + h);
        let beside = self.known(lx, ly, nx + w, ny - 1);
        let rows = (s.h - ly).div_ceil(dy) / unit;
        let cols = (s.w - lx).div_ceil(dx) / unit;
        for i in 0..side {
            // Units counted away from the corner.
            let far = side / 2 <= i;
            known[side - 1 - i] = (if far { below } else { left }) && i < rows;
            known[side + 1 + i] = (if far { beside } else { above }) && i < cols;
        }
        known[side] = corner;
        if self.p.constrained {
            self.constrain(&mut known, (lx, ly), (side, unit), (dx, dy));
        }
        known
    }
    fn constrain(
        &self,
        known: &mut [bool],
        (lx, ly): (usize, usize),
        (side, unit): (usize, usize),
        (dx, dy): (usize, usize),
    ) {
        let s = self.s;
        let intra = |x: usize, y: usize| self.pic.info[self.pic.cell(x, y)] & Canvas::INTRA != 0;
        for i in 0..side {
            let k = i * unit;
            known[side - 1 - i] &= lx > 0 && intra(lx - 1, (ly + k * dy).min(s.h - 1));
            known[side + 1 + i] &= ly > 0 && intra((lx + k * dx).min(s.w - 1), ly - 1);
        }
        known[side] &= lx > 0 && ly > 0 && intra(lx - 1, ly - 1)
    }

    fn intra_shape(&self, comp: &Component) -> intra::Shape {
        let s = self.s;
        let c = comp.c;
        intra::Shape {
            n: 1 << comp.l,
            mode: comp.mode,
            depth: s.depth[c.min(1)],
            luma: c == 0,
            smooth: (c == 0 || s.format == 3) && !s.range.unsmoothed,
            strong: s.smoothing && c == 0,
            exact: s.range.implicit && self.state.lossless,
        }
    }
    fn intra(&mut self, comp: &Component) {
        let shape = self.intra_shape(comp);
        let (x, y) = comp.at;
        let (c, n) = (comp.c, shape.n);
        let s = self.s;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        // Neighbours are known in units of 4x4 luma cells.
        let unit = 4 / dx.max(dy);
        let side = 2 * n / unit;
        let known = self.neighbours(comp.luma, (n, unit), (dx, dy));
        let plane = &mut self.pic.planes[c];
        let depth = s.depth[c.min(1)];
        let stride = plane.stride;
        // The line above is not finished yet.
        let first = y.saturating_sub(1) * stride;
        let at = y * stride + x - first;
        let data = plane.data.from(first);
        let mut line = intra::gather((data, stride, at), (n, unit), &known[..2 * side + 1], depth);
        intra::predict(data, (stride, at), &mut line, shape)
    }
    /// Predict and reconstruct one block of one component.
    fn component(&mut self, comp: Component) -> Option<()> {
        if !self.state.inter {
            self.intra(&comp)
        }
        let Component {
            c,
            l,
            coded,
            weight,
            ..
        } = comp;
        let n = 1usize << l;
        let area = n * n;
        let depth = self.s.depth[c.min(1)];
        let keep = c == 0 && self.p.cross;
        if keep && !coded {
            self.luma[..area].fill(0)
        }
        if !coded && weight == 0 {
            return Some(());
        }
        if coded {
            self.coefficients(l, c, depth, comp.mode)?
        }
        self.add_component(&comp, keep, depth, n);
        Some(())
    }
    fn add_component(&mut self, comp: &Component, keep: bool, depth: usize, n: usize) {
        let Component {
            at: (x, y),
            c,
            weight,
            ..
        } = *comp;
        let s = self.s;
        let area = n * n;
        if keep {
            self.luma[..area].copy_from_slice(&self.block[..area])
        }
        if weight != 0 {
            for (a, b) in self.block[..area].iter_mut().zip(&self.luma[..area]) {
                *a += (weight * ((b << depth) >> s.depth[0])) >> 3
            }
        }
        let plane = &mut self.pic.planes[c];
        let at = y * plane.stride + x;
        transform::add(
            plane.data.from(at),
            plane.stride,
            self.block,
            n,
            ((1u32 << depth) - 1) as i32,
        );
        self.block[..area].fill(0);
    }
    fn component_qp(&self, c: usize, depth: usize) -> i32 {
        let s = self.s;
        let offset = 6 * (depth as i32 - 8);
        (if c == 0 {
            self.qp
        } else {
            let sum = self.qp + self.h.chroma[c - 1] + self.state.offsets[c - 1];
            chroma_qp(sum.clamp(-offset, 57), s.format)
        }) + offset
    }
    /// Read a block and turn its coefficients into a residual.
    fn coefficients(&mut self, l: usize, c: usize, depth: usize, mode: usize) -> Option<()> {
        let s = self.s;
        let inter = self.state.inter;
        let qp = self.component_qp(c, depth);
        let scan = scan_order(inter, l, (c, s.format), mode);
        let scaling = s.scaling.as_deref().map(|standard| {
            let lists = self.p.scaling.as_deref().unwrap_or(standard);
            lists.0[l - 2][3 * inter as usize + c].as_slice()
        });
        let lossless = self.state.lossless;
        let o = Coding {
            l,
            c,
            scan,
            inter,
            lossless,
            mode,
            hide: self.p.hide,
            skip: self.p.skip.then_some(self.p.skip_size),
            qp,
            depth,
            scaling,
            range: s.range,
        }
        .read(&mut self.r, self.block)?;
        self.reconstruct(l, c, depth, o);
        Some(())
    }
    fn reconstruct(&mut self, l: usize, c: usize, depth: usize, o: residual::Outcome) {
        let s = self.s;
        let inter = self.state.inter;
        let lossless = self.state.lossless;
        let range = if s.range.extended {
            15.max(depth + 6)
        } else {
            15
        };
        let shift = (20 - depth as i32).max(if s.range.extended { 11 } else { 0 }) as u32;
        if lossless || o.skipped {
            self.bypass_transform(l, shift, o);
            return;
        }
        let block = &mut *self.block;
        let sine = !inter && c == 0 && l == 2;
        if s.range.extended {
            transform::extended(block, l, sine, (shift, range))
        } else if sine {
            transform::sine(block, shift)
        } else {
            transform::inverse(block, l, (o.cols, o.rows), shift)
        }
    }
    fn bypass_transform(&mut self, l: usize, shift: u32, o: residual::Outcome) {
        let s = self.s;
        let inter = self.state.inter;
        let n = 1usize << l;
        let area = n * n;
        let block = &mut *self.block;
        let rotate = s.range.rotation && l == 2 && !inter;
        if rotate {
            block[..area].reverse()
        }
        if o.skipped {
            let mut up = 5;
            if s.range.extended {
                up = up.min(shift as usize - 2)
            }
            let up = up + l;
            for v in &mut block[..area] {
                *v = ((((*v as i64) << up) + (1 << (shift - 1))) >> shift) as i32
            }
        }
        accumulate(&mut block[..area], n, o.steps);
    }
}

#[test]
fn deep_nodes_keep_the_top_partition_and_immediate_chroma_origin() {
    let top = Node::root(16, 48, 5).child(2);
    let leaf = top.child(1).child(3);
    assert_eq!((leaf.x, leaf.y, leaf.l), (28, 68, 2));
    assert_eq!((leaf.index, leaf.part, leaf.d), (3, 2, 3));
    assert_eq!(leaf.base, (24, 64));
}

fn accumulate(block: &mut [i32], n: usize, steps: Option<bool>) {
    match steps {
        Some(false) => {
            for row in block.chunks_exact_mut(n) {
                for i in 1..n {
                    row[i] += row[i - 1]
                }
            }
        }
        Some(true) => {
            for i in n..block.len() {
                block[i] += block[i - n]
            }
        }
        None => (),
    }
}
#[test]
fn residual_steps_restart_at_each_row_or_column() {
    let mut block = [1, 2, 3, 4];
    accumulate(&mut block, 2, Some(false));
    assert_eq!(block, [1, 3, 3, 7]);
    accumulate(&mut block, 2, Some(true));
    assert_eq!(block, [1, 3, 4, 10]);
}

#[test]
fn chroma_waits_for_last_subsampled_quarter() {
    let node = Node::root(8, 16, 3);
    assert_eq!(node.child(0).chroma(1), None);
    assert_eq!(node.child(2).chroma(2), None);
    assert_eq!(node.child(3).chroma(1), Some(((8, 16), 2)));
    assert_eq!(node.child(3).chroma(3), Some(((12, 20), 2)));
    assert_eq!(node.child(3).chroma(0), None);
}
#[test]
fn directional_scans_require_intra_and_eligible_size() {
    assert_eq!(scan_order(false, 3, (1, 1), 10), 0);
    assert_eq!(scan_order(false, 3, (1, 3), 10), 2);
    assert_eq!(scan_order(false, 2, (1, 1), 26), 1);
    assert_eq!(scan_order(true, 2, (1, 1), 26), 0);
}
