// Coding quadtree, coding units and transform units, H.265 7.3.8.
use super::{context::*, residual::Coding, *};
/// The intra directions of 4:2:2 chroma, Table 8-3.
static HALF: [u8; 35] = [
    0, 1, 2, 2, 2, 2, 3, 5, 7, 8, 10, 12, 13, 15, 17, 18, 19, 20, 21, 22, 23, 23, 24, 24, 25, 25,
    26, 27, 27, 28, 28, 29, 29, 30, 31,
];
/// Position of a 4x4 cell in decoding order inside a 64x64 block.
static MORTON: [u8; 256] = {
    let mut v = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut b = 0;
        while b < 4 {
            v[i] |= ((i >> b & 1) << (2 * b) | (i >> (4 + b) & 1) << (2 * b + 1)) as u8;
            b += 1
        }
        i += 1
    }
    v
};
fn chroma_qp(qp: i32, format: usize) -> i32 {
    if format != 1 {
        qp.min(51)
    } else if qp < 30 {
        qp
    } else if qp > 43 {
        qp - 6
    } else {
        [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37][(qp - 30) as usize]
    }
}
/// One decoding thread's state for a run of coding tree blocks.
pub struct Worker<'a> {
    pub r: Cabac<'a>,
    pub s: &'a Sequence,
    pub p: &'a Parameters,
    pub h: &'a Slice,
    pub refs: &'a [Vec<Reference>; 2],
    /// Count and long-term mark of every reference.
    pub table: [[(i32, bool); 16]; 2],
    /// Every reference precedes the picture in output order.
    pub forward: bool,
    pub pic: &'a mut Canvas,
    pub slice: u16,
    pub tile: u16,
    pub qp: i32,
    pub predicted: &'a mut [predict::Samples; 2],
    pub block: &'a mut transform::Block,
    pub luma: &'a mut transform::Block,
    pub state: State,
}
/// State of the coding unit being read.
#[derive(Default)]
pub struct State {
    delta: bool,
    offset: bool,
    offsets: [i32; 2],
    lossless: bool,
    inter: bool,
    small: bool,
    modes: [usize; 4],
    chroma: [usize; 4],
    /// Chroma directions copied from luma allow cross-component prediction.
    derived: [bool; 4],
    depth: usize,
    split: bool,
}
/// Coded block flags: two chroma blocks above each other per component.
type Flags = [[bool; 2]; 2];
impl Worker<'_> {
    pub fn known(&self, x: usize, y: usize, nx: isize, ny: isize) -> bool {
        if nx < 0 || ny < 0 || nx as usize >= self.s.w || ny as usize >= self.s.h {
            return false;
        }
        let (nx, ny) = (nx as usize, ny as usize);
        let l = self.s.ctb;
        if nx >> l == x >> l && ny >> l == y >> l {
            let at = |x: usize, y: usize| {
                MORTON[(y / 4 % 16) << 4 | (x / 4 % 16)] >> (2 * (self.s.min_t - 2))
            };
            return at(nx, ny) <= at(x, y);
        }
        self.reaches((ny >> l) * self.pic.ctbs + (nx >> l))
    }
    /// A decoded block of the same slice and tile.
    pub fn reaches(&self, ctb: usize) -> bool {
        let slice = self.pic.slice.all()[ctb];
        slice != Canvas::NONE
            && self.pic.tile[ctb] == self.tile
            && self.pic.slices[slice as usize].first == self.h.first
    }
    pub fn offsets(&mut self, col: usize, row: usize) {
        let k = row * self.pic.ctbs + col;
        let mut values = [Sao::default(); 3];
        if self.h.sao.contains(&true) {
            if col > 0 && self.reaches(k - 1) && self.r.bin(SAOM) {
                values = self.pic.sao[k - 1]
            } else if row > 0 && self.reaches(k - self.pic.ctbs) && self.r.bin(SAOM) {
                values = self.pic.sao[k - self.pic.ctbs]
            } else {
                for i in 0..self.pic.planes.len() {
                    let uv = i.min(1);
                    if !self.h.sao[uv] {
                        continue;
                    }
                    let mut v = if i == 2 { values[1] } else { Sao::default() };
                    if i < 2 && self.r.bin(SAOT) {
                        v.kind = 1 + self.r.bypass() as u8
                    }
                    if v.kind == 0 {
                        continue;
                    }
                    let max = (1 << (self.s.depth[uv].min(10) - 5)) - 1;
                    for a in &mut v.offset {
                        *a = 0;
                        while *a < max && self.r.bypass() {
                            *a += 1
                        }
                    }
                    if v.kind == 1 {
                        for a in &mut v.offset {
                            if *a > 0 && self.r.bypass() {
                                *a = -*a
                            }
                        }
                        v.start = self.r.raw(5) as u8
                    } else {
                        v.offset[2] *= -1;
                        v.offset[3] *= -1;
                        if i < 2 {
                            v.start = self.r.raw(2) as u8
                        }
                    }
                    for a in &mut v.offset {
                        *a <<= self.p.sao_shift[uv]
                    }
                    values[i] = v
                }
            }
        }
        self.pic.sao[k] = values
    }
    fn qp_delta(&mut self) -> Option<()> {
        let mut n = 0;
        while n < 5 && self.r.bin(QP + usize::from(n > 0)) {
            n += 1
        }
        if n == 5 {
            let mut k = 0;
            while self.r.bypass() {
                k += 1;
                if k > 8 {
                    return None;
                }
            }
            n += (1 << k) - 1 + self.r.raw(k) as i32;
        }
        if n != 0 && self.r.bypass() {
            n = -n
        }
        let offset = (self.s.depth[0] as i32 - 8) * 6;
        self.qp = (self.qp + n + 52 + 2 * offset).rem_euclid(52 + offset) - offset;
        self.state.delta = true;
        Some(())
    }
    pub fn tree(&mut self, x: usize, y: usize, l: usize) -> Option<()> {
        let n = 1 << l;
        let s = self.s;
        if x >= s.w || y >= s.h {
            return Some(());
        }
        let depth = s.ctb - l;
        let split = if x + n <= s.w && y + n <= s.h && l > s.min {
            let deeper = |w: &Self, nx: isize, ny: isize| {
                w.known(x, y, nx, ny)
                    && w.pic.depth[w.pic.cell(nx as usize, ny as usize)] as usize > depth
            };
            let c = deeper(self, x as isize - 1, y as isize) as usize
                + deeper(self, x as isize, y as isize - 1) as usize;
            self.r.bin(SPLIT + c)
        } else {
            l > s.min
        };
        let group = self.p.qdepth.unwrap_or(0);
        // Quantisation groups start at their smallest size or at larger units.
        if depth == group || depth < group && !split {
            self.state.delta = false;
            let mask = (1 << s.ctb) - 1;
            let near = |inside: bool, at: usize| {
                if inside {
                    self.pic.qp[at] as i32
                } else {
                    self.qp
                }
            };
            let cell = self.pic.cell(x, y);
            let a = near(x & mask != 0, cell.wrapping_sub(1));
            let b = near(y & mask != 0, cell.wrapping_sub(self.pic.cols));
            self.qp = (a + b + 1) >> 1
        }
        if self.h.chroma_offsets && depth <= self.p.chroma_depth {
            self.state.offset = false
        }
        if split {
            for i in 0..4 {
                self.tree(x + i % 2 * (n / 2), y + i / 2 * (n / 2), l - 1)?
            }
            return Some(());
        }
        self.unit(x, y, l, depth)
    }
    fn unit(&mut self, x: usize, y: usize, l: usize, depth: usize) -> Option<()> {
        let n = 1 << l;
        let s = self.s;
        self.state.lossless = self.p.loss && self.r.bin(LOSS);
        let mut skip = false;
        if self.h.kind != 2 {
            let skipped = |w: &Self, nx: isize, ny: isize| {
                w.known(x, y, nx, ny)
                    && w.pic.info[w.pic.cell(nx as usize, ny as usize)] & Canvas::SKIP != 0
            };
            let c = skipped(self, x as isize - 1, y as isize) as usize
                + skipped(self, x as isize, y as isize - 1) as usize;
            skip = self.r.bin(SKIP + c)
        }
        let inter = skip || self.h.kind != 2 && !self.r.bin(PRED);
        self.state.inter = inter;
        self.state.small = false;
        let mut info = 0;
        if skip {
            info |= Canvas::SKIP
        }
        if !inter {
            info |= Canvas::INTRA
        }
        if self.state.lossless {
            info |= Canvas::EXACT
        }
        // Set the depth first: the delta coded below belongs to the whole unit.
        self.pic.fill(x, y, n, |c, i| {
            c.info[i] = info;
            c.depth[i] = depth as u8;
            c.modes[i] = 1;
        });
        self.pic.mark(x, y, n, n, Canvas::UNITS);
        let mut residual = !skip;
        let mut limit = s.max_split[0];
        self.state.split = false;
        if inter {
            let (merged, mode) = self.inter_block(x, y, l, depth, skip)?;
            if residual && !merged {
                residual = self.r.bin(ROOT)
            }
            self.state.split = s.max_split[0] == 0 && mode != 0
        } else {
            self.pic
                .fill(x, y, n, |c, i| c.motion.from(i)[0] = Motion::INTRA);
            self.state.small = l == s.min && !self.r.bin(PART);
            if !self.state.small
                && let Some(pcm) = s.pcm
                && (pcm.min..=pcm.max).contains(&l)
                && self.r.terminate()
            {
                self.samples(x, y, l, pcm)?;
                residual = false
            } else {
                self.directions(x, y, n);
                limit = s.max_split[1] + self.state.small as usize
            }
        }
        if residual {
            self.state.depth = limit;
            self.transforms(x, y, l, 0, 0, 0, (x, y), [[true; 2]; 2])?
        }
        let qp = self.qp as i8;
        self.pic.fill(x, y, n, |c, i| c.qp[i] = qp);
        Some(())
    }
    fn samples(&mut self, x: usize, y: usize, l: usize, pcm: params::Pcm) -> Option<()> {
        let n = 1 << l;
        let data = self.r.data();
        let start = self.r.position();
        let mut bits = Bits::new(data.get(start..)?);
        let (dx, dy) = self.s.sub();
        for (c, plane) in self.pic.planes.iter_mut().enumerate() {
            let (sx, sy) = if c == 0 { (1, 1) } else { (dx, dy) };
            let depth = pcm.depth[c.min(1)];
            let shift = self.s.depth[c.min(1)] - depth;
            for row in plane
                .data
                .from(y / sy * plane.stride + x / sx)
                .chunks_mut(plane.stride)
                .take(n / sy)
            {
                for v in &mut row[..n / sx] {
                    *v = (bits.get(depth)? << shift) as u16
                }
            }
        }
        self.r.restart(start + bits.pos.div_ceil(8));
        if pcm.unfiltered {
            self.pic.fill(x, y, n, |c, i| c.info[i] |= Canvas::EXACT)
        }
        Some(())
    }
    fn directions(&mut self, x: usize, y: usize, n: usize) {
        let count = if self.state.small { 4 } else { 1 };
        let size = if self.state.small { n / 2 } else { n };
        let mut predicted = [false; 4];
        for v in &mut predicted[..count] {
            *v = self.r.bin(PREV)
        }
        for i in 0..count {
            let (px, py) = (x + i % 2 * size, y + i / 2 * size);
            let index = if predicted[i] {
                if !self.r.bypass() {
                    0
                } else {
                    1 + self.r.bypass() as usize
                }
            } else {
                self.r.raw(5) as usize
            };
            let near = |nx: isize, ny: isize| {
                if self.known(px, py, nx, ny) {
                    self.pic.modes[self.pic.cell(nx as usize, ny as usize)] as usize
                } else {
                    1
                }
            };
            let a = near(px as isize - 1, py as isize);
            let b = if py & ((1 << self.s.ctb) - 1) == 0 {
                1
            } else {
                near(px as isize, py as isize - 1)
            };
            let mut list = if a == b {
                if a < 2 {
                    [0, 1, 26]
                } else {
                    [a, 2 + (a + 29) % 32, 2 + (a - 1) % 32]
                }
            } else {
                let third = if a != 0 && b != 0 {
                    0
                } else if a != 1 && b != 1 {
                    1
                } else {
                    26
                };
                [a, b, third]
            };
            let mode = if predicted[i] {
                list[index]
            } else {
                list.sort_unstable();
                list.iter()
                    .fold(index, |mode, &c| mode + usize::from(mode >= c))
            };
            self.state.modes[i] = mode;
            self.pic.fill(px, py, size, |c, i| c.modes[i] = mode as u8);
        }
        if self.s.format == 0 {
            return;
        }
        let count = if self.s.format == 3 { count } else { 1 };
        for i in 0..count {
            let luma = self.state.modes[i];
            let choice = if self.r.bin(UV) {
                Some(self.r.raw(2) as usize)
            } else {
                None
            };
            self.state.derived[i] = choice.is_none();
            let mode = choice.map_or(luma, |c| {
                let mode = [0, 26, 10, 1][c];
                if mode == luma { 34 } else { mode }
            });
            self.state.chroma[i] = if self.s.format == 2 {
                HALF[mode] as usize
            } else {
                mode
            }
        }
        if count == 1 {
            self.state.chroma = [self.state.chroma[0]; 4];
            self.state.derived = [self.state.derived[0]; 4]
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn transforms(
        &mut self,
        x: usize,
        y: usize,
        l: usize,
        d: usize,
        index: usize,
        part: usize,
        base: (usize, usize),
        mut flags: Flags,
    ) -> Option<()> {
        let s = self.s;
        let split =
            if l <= s.max_t && l > s.min_t && d < self.state.depth && !(self.state.small && d == 0)
            {
                self.r.bin(TSPLIT + 5 - l)
            } else {
                l > s.max_t || self.state.small && d == 0 || self.state.split && d == 0
            };
        if s.format == 0 {
            flags = [[false; 2]; 2]
        } else if l > 2 || s.format == 3 {
            for f in &mut flags {
                if !f.contains(&true) {
                    continue;
                }
                let context = if d == 4 { DEEP } else { CHROMA + d };
                f[0] = self.r.bin(context);
                f[1] = s.format == 2 && (!split || l == 3) && self.r.bin(context)
            }
        }
        if split {
            let half = 1 << (l - 1);
            for i in 0..4 {
                self.transforms(
                    x + i % 2 * half,
                    y + i / 2 * half,
                    l - 1,
                    d + 1,
                    i,
                    if d == 0 { i } else { part },
                    (x, y),
                    flags,
                )?
            }
            return Some(());
        }
        let any = flags.as_flattened().contains(&true);
        let luma = if !self.state.inter || d != 0 || any {
            self.r.bin(LUMA + usize::from(d == 0))
        } else {
            true
        };
        let n = 1 << l;
        self.pic.mark(x, y, n, n, Canvas::UNITS);
        if luma {
            self.pic.fill(x, y, n, |c, i| c.info[i] |= Canvas::CODED)
        }
        if luma || any {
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
        }
        let mode = if self.state.small {
            self.state.modes[part]
        } else {
            self.state.modes[0]
        };
        self.component(x, y, (x, y), l, 0, luma, mode, 0)?;
        if s.format == 0 {
            return Some(());
        }
        let (dx, dy) = s.sub();
        let (at, size) = if s.format == 3 {
            ((x, y), l)
        } else if l > 2 {
            ((x, y), l - 1)
        } else if index == 3 {
            (base, 2)
        } else {
            return Some(());
        };
        let mode = self.state.chroma[part];
        let cross = self.p.cross && luma && (self.state.inter || self.state.derived[part]);
        for c in 1..3 {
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
            for i in 0..if s.format == 2 { 2 } else { 1 } {
                let (cx, cy) = (at.0 / dx, at.1 / dy + (i << size));
                self.component(
                    cx,
                    cy,
                    (at.0, at.1 + ((i << size) * dy)),
                    size,
                    c,
                    flags[c - 1][i],
                    mode,
                    weight,
                )?
            }
        }
        Some(())
    }
    fn intra(
        &mut self,
        x: usize,
        y: usize,
        (lx, ly): (usize, usize),
        l: usize,
        c: usize,
        mode: usize,
    ) {
        let s = self.s;
        let n = 1usize << l;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        // Neighbours are known in units of 4x4 luma cells.
        let unit = 4 / dx.max(dy);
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
            let intra =
                |x: usize, y: usize| self.pic.info[self.pic.cell(x, y)] & Canvas::INTRA != 0;
            for i in 0..side {
                let k = i * unit;
                known[side - 1 - i] &= lx > 0 && intra(lx - 1, (ly + k * dy).min(s.h - 1));
                known[side + 1 + i] &= ly > 0 && intra((lx + k * dx).min(s.w - 1), ly - 1);
            }
            known[side] &= lx > 0 && ly > 0 && intra(lx - 1, ly - 1)
        }
        let plane = &mut self.pic.planes[c];
        let depth = s.depth[c.min(1)];
        let stride = plane.stride;
        // The line above is not finished yet.
        let first = y.saturating_sub(1) * stride;
        let at = y * stride + x - first;
        let data = plane.data.from(first);
        let mut line = intra::gather(data, stride, at, n, unit, &known[..2 * side + 1], depth);
        intra::predict(
            data,
            stride,
            at,
            &mut line,
            intra::Shape {
                n,
                mode,
                depth,
                luma: c == 0,
                smooth: (c == 0 || s.format == 3) && !s.range.unsmoothed,
                strong: s.smoothing && c == 0,
                exact: s.range.implicit && self.state.lossless,
            },
        )
    }
    /// Predict and reconstruct one block of one component.
    #[allow(clippy::too_many_arguments)]
    fn component(
        &mut self,
        x: usize,
        y: usize,
        luma: (usize, usize),
        l: usize,
        c: usize,
        coded: bool,
        mode: usize,
        weight: i32,
    ) -> Option<()> {
        let s = self.s;
        let n = 1usize << l;
        let area = n * n;
        if !self.state.inter {
            self.intra(x, y, luma, l, c, mode)
        }
        let depth = s.depth[c.min(1)];
        let keep = c == 0 && self.p.cross;
        if keep && !coded {
            self.luma[..area].fill(0)
        }
        if !coded && weight == 0 {
            return Some(());
        }
        if coded {
            self.coefficients(l, c, depth, mode)?
        }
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
        Some(())
    }
    /// Read a block and turn its coefficients into a residual.
    fn coefficients(&mut self, l: usize, c: usize, depth: usize, mode: usize) -> Option<()> {
        let s = self.s;
        let n = 1usize << l;
        let area = n * n;
        let inter = self.state.inter;
        let offset = 6 * (depth as i32 - 8);
        let qp = if c == 0 {
            self.qp
        } else {
            let sum = self.qp + self.h.chroma[c - 1] + self.state.offsets[c - 1];
            chroma_qp(sum.clamp(-offset, 57), s.format)
        } + offset;
        let scan = if !inter && (l == 2 || l == 3 && (c == 0 || s.format == 3)) {
            match mode {
                6..=14 => 2,
                22..=30 => 1,
                _ => 0,
            }
        } else {
            0
        };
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
        let range = if s.range.extended {
            15.max(depth + 6)
        } else {
            15
        };
        let shift = (20 - depth as i32).max(if s.range.extended { 11 } else { 0 }) as u32;
        let block = &mut *self.block;
        let rotate = s.range.rotation && l == 2 && !inter;
        if lossless || o.skipped {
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
                    *v = (((*v as i64) << up) + (1 << (shift - 1)) >> shift) as i32
                }
            }
            match o.steps {
                Some(false) => {
                    for row in block[..area].chunks_exact_mut(n) {
                        for i in 1..n {
                            row[i] += row[i - 1]
                        }
                    }
                }
                Some(true) => {
                    for i in n..area {
                        block[i] += block[i - n]
                    }
                }
                None => (),
            }
        } else {
            let sine = !inter && c == 0 && l == 2;
            if s.range.extended {
                transform::extended(block, l, sine, shift, range)
            } else if sine {
                transform::sine(block, shift)
            } else {
                transform::inverse(block, l, o.cols, o.rows, shift)
            }
        }
        Some(())
    }
}
