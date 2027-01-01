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
pub(super) fn chroma_qp(qp: i32, format: usize) -> i32 {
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
fn intra_mode(a: usize, b: usize, predicted: bool, index: usize) -> usize {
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
    if predicted {
        list[index]
    } else {
        list.sort_unstable();
        list.iter()
            .fold(index, |mode, &c| mode + usize::from(mode >= c))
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
    pub predicted: &'a mut predict::Room,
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
mod reconstruction;
use reconstruction::Node;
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
                self.read_offsets(&mut values);
            }
        }
        self.pic.sao[k] = values;
    }
    fn read_offsets(&mut self, values: &mut [Sao; 3]) {
        for i in 0..self.pic.planes.len() {
            let uv = i.min(1);
            if !self.h.sao[uv] {
                continue;
            }
            values[i] = self.sao_plane(i, values[1])
        }
    }
    // The second chroma plane shares the type and edge class with the first.
    fn sao_plane(&mut self, i: usize, first: Sao) -> Sao {
        let uv = i.min(1);
        let mut v = if i == 2 { first } else { Sao::default() };
        if i < 2 && self.r.bin(SAOT) {
            v.kind = 1 + self.r.bypass() as u8
        }
        if v.kind == 0 {
            return v;
        }
        let max = (1 << (self.s.depth[uv].min(10) - 5)) - 1;
        for a in &mut v.offset {
            *a = 0;
            while *a < max && self.r.bypass() {
                *a += 1
            }
        }
        self.sign_offsets(i, &mut v);
        for a in &mut v.offset {
            *a <<= self.p.sao_shift[uv]
        }
        v
    }
    fn sign_offsets(&mut self, i: usize, v: &mut Sao) {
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
}

impl Worker<'_> {
    pub fn tree(&mut self, x: usize, y: usize, l: usize) -> Option<()> {
        let n = 1 << l;
        let s = self.s;
        if x >= s.w || y >= s.h {
            return Some(());
        }
        let depth = s.ctb - l;
        let split = self.tree_split((x, y), l, depth);
        let group = self.p.qdepth.unwrap_or(0);
        // Quantisation groups start at their smallest size or at larger units.
        if depth == group || depth < group && !split {
            self.start_group(x, y)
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

    fn tree_split(&mut self, (x, y): (usize, usize), l: usize, depth: usize) -> bool {
        let n = 1 << l;
        let s = self.s;
        if x + n <= s.w && y + n <= s.h && l > s.min {
            let deeper = |w: &Self, nx: isize, ny: isize| {
                w.known(x, y, nx, ny)
                    && w.pic.depth[w.pic.cell(nx as usize, ny as usize)] as usize > depth
            };
            let c = deeper(self, x as isize - 1, y as isize) as usize
                + deeper(self, x as isize, y as isize - 1) as usize;
            self.r.bin(SPLIT + c)
        } else {
            l > s.min
        }
    }
    fn start_group(&mut self, x: usize, y: usize) {
        let s = self.s;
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
    fn unit(&mut self, x: usize, y: usize, l: usize, depth: usize) -> Option<()> {
        let n = 1 << l;
        let s = self.s;
        self.state.lossless = self.p.loss && self.r.bin(LOSS);
        let skip = self.read_skip(x, y);
        let inter = skip || self.h.kind != 2 && !self.r.bin(PRED);
        self.state.inter = inter;
        self.state.small = false;
        self.mark_unit((x, y), n, depth, skip);
        self.state.split = false;
        let residual = if inter {
            let (merged, mode) = self.inter_block((x, y), l, depth, skip)?;
            let residual = !skip && (merged || self.r.bin(ROOT));
            self.state.split = s.max_split[0] == 0 && mode != 0;
            residual
        } else {
            self.intra_unit(x, y, l)?
        };
        if residual {
            self.state.depth = if inter {
                s.max_split[0]
            } else {
                s.max_split[1] + self.state.small as usize
            };
            self.transforms(Node::root(x, y, l), [[true; 2]; 2])?
        }
        let qp = self.qp as i8;
        self.pic.fill(x, y, n, |c, i| c.qp[i] = qp);
        Some(())
    }

    fn read_skip(&mut self, x: usize, y: usize) -> bool {
        if self.h.kind == 2 {
            return false;
        }
        let skipped = |w: &Self, nx: isize, ny: isize| {
            w.known(x, y, nx, ny)
                && w.pic.info[w.pic.cell(nx as usize, ny as usize)] & Canvas::SKIP != 0
        };
        let c = skipped(self, x as isize - 1, y as isize) as usize
            + skipped(self, x as isize, y as isize - 1) as usize;
        self.r.bin(SKIP + c)
    }

    fn mark_unit(&mut self, (x, y): (usize, usize), n: usize, depth: usize, skip: bool) {
        let inter = self.state.inter;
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
        self.pic.mark([x, y, n, n], Canvas::UNITS);
    }
    fn intra_unit(&mut self, x: usize, y: usize, l: usize) -> Option<bool> {
        let n = 1 << l;
        let s = self.s;
        self.pic
            .fill(x, y, n, |c, i| c.motion.from(i)[0] = Motion::INTRA);
        self.state.small = l == s.min && !self.r.bin(PART);
        if !self.state.small
            && let Some(pcm) = s.pcm
            && (pcm.min..=pcm.max).contains(&l)
            && self.r.terminate()
        {
            self.samples(x, y, l, pcm)?;
            return Some(false);
        }
        self.directions(x, y, n);
        Some(true)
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
        for (i, &is_predicted) in predicted[..count].iter().enumerate() {
            let (px, py) = (x + i % 2 * size, y + i / 2 * size);
            let mode = self.read_direction(px, py, is_predicted);
            self.state.modes[i] = mode;
            self.pic.fill(px, py, size, |c, i| c.modes[i] = mode as u8);
        }
        self.chroma_directions(count)
    }
    fn read_direction(&mut self, px: usize, py: usize, is_predicted: bool) -> usize {
        let index = if is_predicted {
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
        intra_mode(a, b, is_predicted, index)
    }

    fn chroma_directions(&mut self, count: usize) {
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
}

#[cfg(test)]
mod tests;
