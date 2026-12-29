//! Motion vector prediction (sections 7.9 and 7.10 of the specification).
use super::Frame;
use super::block::{Mi, Tile, modes};
use super::header::{ALTREF, ALTREF2, BWDREF, GOLDEN, Header, LAST, Sequence};
use super::tables::*;
use crate::pool::Field;
use std::sync::Arc;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mv {
    pub y: i16,
    pub x: i16,
}
impl Mv {
    fn negate(self) -> Self {
        Self {
            y: -self.y,
            x: -self.x,
        }
    }
    fn far(self, o: Self) -> bool {
        let d = |a: i16, b: i16| (a as i32 - b as i32).abs() >= 16;
        d(self.y, o.y) || d(self.x, o.x)
    }
}
/// Motion of one 8x8 block kept for later frames; reference 0 means none.
#[derive(Clone, Copy, Default)]
pub struct Saved {
    pub reference: u8,
    pub mv: Mv,
}
impl Saved {
    /// The motion of a block to keep; `past` tells which references come
    /// before the frame.
    pub fn of(m: &Mi, past: &[bool; 8]) -> Self {
        let mut v = Self::default();
        for (r, mv) in m.refs.into_iter().zip(m.mv) {
            let small = mv.y.unsigned_abs() <= 4095 && mv.x.unsigned_abs() <= 4095;
            if r > 0 && past[r as usize & 7] && small {
                v = Self {
                    reference: r as u8,
                    mv,
                };
            }
        }
        v
    }
}
/// Motion crossing an 8x8 block of the current frame and the number of
/// frames it spans; zero means none.
#[derive(Clone, Copy, Default)]
pub struct Projected {
    span: u8,
    mv: Mv,
}
const MAX_DISTANCE: i32 = 31;

pub fn round_signed(v: i32, n: u32) -> i32 {
    let r = (v.wrapping_abs().wrapping_add(1 << n >> 1)) >> n;
    if v < 0 { -r } else { r }
}
fn project(mv: Mv, distance: i32, span: u8) -> Mv {
    let scale = distance.clamp(-MAX_DISTANCE, MAX_DISTANCE) * DIV_MULT[span as usize];
    let f = |v: i16| round_signed(v as i32 * scale, 14).clamp(-16383, 16383) as i16;
    Mv {
        y: f(mv.y),
        x: f(mv.x),
    }
}
/// A reference whose motion is carried over to the current frame.
pub struct Source {
    motion: Field<Saved>,
    /// Backward references move the other way.
    sign: i32,
    /// Frames from the reference to the current frame, and from each of its
    /// own references to it.
    distance: i32,
    spans: [i32; 8],
}
/// Find the references that tell about the motion of a frame, in the order in
/// which they count.
pub fn sources(s: &Sequence, h: &Header, refs: &[Option<Arc<Frame>>; 7]) -> Option<Vec<Source>> {
    let mut out = vec![];
    let mut add = |src: usize, sign: i32| -> Option<bool> {
        let r = refs[src - 1].as_ref()?;
        let same = (r.header.mi_rows, r.header.mi_cols) == (h.mi_rows, h.mi_cols);
        let Some(motion) = r.motion.clone().filter(|_| same) else {
            return Some(false);
        };
        let distance = s.distance(h.hints[src], h.order);
        if distance.abs() <= MAX_DISTANCE {
            out.push(Source {
                motion,
                sign,
                distance,
                spans: std::array::from_fn(|i| s.distance(h.hints[src], r.header.hints[i])),
            });
        }
        Some(true)
    };
    let last_alt = refs[0].as_ref()?.header.hints[ALTREF];
    if last_alt != h.hints[GOLDEN] {
        add(LAST, -1)?;
    }
    let mut left = 1;
    for r in [BWDREF, ALTREF2, ALTREF] {
        if s.distance(h.hints[r], h.order) > 0 && (r != ALTREF || left >= 0) && add(r, 1)? {
            left -= 1;
        }
    }
    if left >= 0 {
        add(LAST + 1, -1)?;
    }
    Some(out)
}
/// Estimate the motion field for 8 rows of 8x8 blocks, which motion never
/// leaves up or down. The field holds the rows of the whole frame.
pub fn motion_rows(sources: &[Source], h: &Header, top: usize, field: &mut [Projected]) {
    let (w8, h8) = (h.mi_cols / 2, h.mi_rows / 2);
    let end = (top + 8).min(h8);
    field[top * w8..end * w8].fill(Projected::default());
    for r in sources {
        let motion = r.motion.get(end);
        for (y, row) in motion.chunks_exact(w8).enumerate().take(end).skip(top) {
            for (x, v) in row.iter().enumerate() {
                let span = r.spans[v.reference as usize];
                if v.reference == 0 || !(1..=MAX_DISTANCE).contains(&span) {
                    continue;
                }
                let p = project(v.mv, r.distance * r.sign, span as u8);
                let place = |at: usize, delta: i16, max: usize, off: i32| {
                    let base = (at & !7) as i32;
                    let v = at as i32 + r.sign * (delta as i32 / 64);
                    (v >= 0 && v < max as i32 && v >= base - off && v < base + 8 + off)
                        .then_some(v as usize)
                };
                if let (Some(py), Some(px)) = (place(y, p.y, h8, 0), place(x, p.x, w8, 8)) {
                    field[py * w8 + px] = Projected {
                        span: span as u8,
                        mv: v.mv,
                    };
                }
            }
        }
    }
}

/// Candidate vectors of a block with the contexts derived from them.
#[derive(Default)]
pub struct Stack {
    pub mv: [[Mv; 2]; 9],
    weight: [u32; 9],
    pub count: usize,
    pub global: [Mv; 2],
    news: usize,
    found: bool,
    pub new_ctx: usize,
    pub zero_ctx: usize,
    pub ref_ctx: usize,
}
const NEAR: u32 = 640;
impl Stack {
    fn push(&mut self, mv: [Mv; 2], weight: u32) {
        if let Some(i) = self.mv[..self.count].iter().position(|v| *v == mv) {
            self.weight[i] += weight;
        } else if self.count < 8 {
            self.mv[self.count] = mv;
            self.weight[self.count] = weight;
            self.count += 1;
        }
    }
    fn sort(&mut self, start: usize, mut end: usize) {
        while end > start {
            let mut last = start;
            for i in start + 1..end {
                if self.weight[i - 1] < self.weight[i] {
                    self.weight.swap(i - 1, i);
                    self.mv.swap(i - 1, i);
                    last = i;
                }
            }
            end = last;
        }
    }
    pub fn drl_ctx(&self, i: usize) -> usize {
        if i + 1 >= self.count {
            0
        } else if self.weight[i] < NEAR {
            2
        } else {
            (self.weight[i + 1] < NEAR) as usize
        }
    }
}
fn has_new(mode: u8) -> bool {
    use modes::*;
    matches!(
        mode,
        NEW | NEW_NEW | NEAR_NEW | NEW_NEAR | NEAREST_NEW | NEW_NEAREST
    )
}

impl Tile<'_, '_> {
    pub fn inside(&self, row: isize, col: isize) -> bool {
        let r = &self.c.area;
        row >= r.top as isize
            && row < r.bottom as isize
            && col >= r.left as isize
            && col < r.right as isize
    }
    pub fn at(&self, row: usize, col: usize) -> &Mi {
        &self.m.mi[row * self.m.stride + col]
    }
    fn lower(&self, mv: Mv) -> Mv {
        if self.h.high_precision {
            return mv;
        }
        let f = |v: i16| {
            if self.h.integer_mv {
                let a = (v.abs() + 3) >> 3 << 3;
                if v > 0 { a } else { -a }
            } else {
                v - (v & 1) * v.signum()
            }
        };
        Mv {
            y: f(mv.y),
            x: f(mv.x),
        }
    }
    fn global_mv(&self, r: i8) -> Mv {
        let h = self.h;
        let (kind, g) = h.gm[r.max(0) as usize];
        if r <= 0 || kind == 0 {
            return Mv::default();
        }
        let (y, x) = if kind == 1 {
            (g[0] >> 13, g[1] >> 13)
        } else {
            let x = (self.b.col * 4 + self.b.w4 * 2) as i32 - 1;
            let y = (self.b.row * 4 + self.b.h4 * 2) as i32 - 1;
            let one = 1 << 16;
            let sum = |a: i32, b: i32, c: i32| {
                a.wrapping_mul(x)
                    .wrapping_add(b.wrapping_mul(y))
                    .wrapping_add(c)
            };
            let xc = sum(g[2] - one, g[3], g[0]);
            let yc = sum(g[4], g[5] - one, g[1]);
            if h.high_precision {
                (round_signed(yc, 13), round_signed(xc, 13))
            } else {
                (round_signed(yc, 14) * 2, round_signed(xc, 14) * 2)
            }
        };
        self.lower(Mv {
            y: y.clamp(-32767, 32767) as i16,
            x: x.clamp(-32767, 32767) as i16,
        })
    }
    fn candidate(&self, s: &mut Stack, row: usize, col: usize, weight: u32) {
        let c = self.at(row, col);
        let refs = self.b.mi.refs;
        if !c.inter {
            return;
        }
        let wide = MI_W[c.size as usize].min(MI_H[c.size as usize]) >= 2;
        let global = |mode: u8| matches!(mode, modes::GLOBAL | modes::GLOBAL_GLOBAL);
        let warped = |r: i8| self.h.gm[r.max(0) as usize].0 > 1;
        if refs[1] <= 0 {
            for i in 0..2 {
                if c.refs[i] == refs[0] {
                    let mv = if global(c.mode) && warped(refs[0]) && wide {
                        s.global[0]
                    } else {
                        c.mv[i]
                    };
                    s.news += has_new(c.mode) as usize;
                    s.found = true;
                    s.push([self.lower(mv), Mv::default()], weight);
                }
            }
        } else if c.refs == refs {
            let mv = std::array::from_fn(|i| {
                self.lower(if c.mode == modes::GLOBAL_GLOBAL && warped(refs[i]) {
                    s.global[i]
                } else {
                    c.mv[i]
                })
            });
            s.news += has_new(c.mode) as usize;
            s.found = true;
            s.push(mv, weight);
        }
    }
    fn scan_row(&self, s: &mut Stack, delta: isize) -> bool {
        let b = &self.b;
        let end = b.w4.min(self.h.mi_cols - b.col).min(16);
        let far = delta < -1;
        let row = b.row as isize + delta + if far { (b.row & 1) as isize } else { 0 };
        let col = b.col + if far { 1 - (b.col & 1) } else { 0 };
        let least = if b.w4 >= 16 { 4 } else { 1 + far as usize };
        s.found = false;
        let mut i = 0;
        while i < end && self.inside(row, (col + i) as isize) {
            let row = row as usize;
            let n = (MI_W[self.at(row, col + i).size as usize] as usize)
                .min(b.w4)
                .max(least);
            self.candidate(s, row, col + i, n as u32 * 2);
            i += n;
        }
        s.found
    }
    fn scan_col(&self, s: &mut Stack, delta: isize) -> bool {
        let b = &self.b;
        let end = b.h4.min(self.h.mi_rows - b.row).min(16);
        let far = delta < -1;
        let col = b.col as isize + delta + if far { (b.col & 1) as isize } else { 0 };
        let row = b.row + if far { 1 - (b.row & 1) } else { 0 };
        let least = if b.h4 >= 16 { 4 } else { 1 + far as usize };
        s.found = false;
        let mut i = 0;
        while i < end && self.inside((row + i) as isize, col) {
            let col = col as usize;
            let n = (MI_H[self.at(row + i, col).size as usize] as usize)
                .min(b.h4)
                .max(least);
            self.candidate(s, row + i, col, n as u32 * 2);
            i += n;
        }
        s.found
    }
    fn scan_point(&self, s: &mut Stack, dr: isize, dc: isize) -> bool {
        let (row, col) = (self.b.row as isize + dr, self.b.col as isize + dc);
        s.found = false;
        if self.inside(row, col) && self.at(row as usize, col as usize).written() {
            self.candidate(s, row as usize, col as usize, 4);
        }
        s.found
    }
    fn temporal(&self, s: &mut Stack, dr: usize, dc: isize) {
        let (row, col) = (
            (self.b.row + dr) | 1,
            self.b.col.wrapping_add_signed(dc) | 1,
        );
        if !self.inside(row as isize, col as isize) {
            return;
        }
        let first = dr == 0 && dc == 0;
        if first {
            s.zero_ctx = 1;
        }
        let p = self.field[(row >> 1) * (self.h.mi_cols / 2) + (col >> 1)];
        if p.span == 0 {
            return;
        }
        let refs = self.b.mi.refs;
        let count = 1 + (refs[1] > 0) as usize;
        let mut mv = [Mv::default(); 2];
        for i in 0..count {
            let d = self.distance[refs[i] as usize];
            mv[i] = self.lower(project(p.mv, d, p.span));
        }
        if first {
            s.zero_ctx = (0..count).any(|i| mv[i].far(s.global[i])) as usize;
        }
        s.push(mv, 2);
    }
    pub fn find_mv_stack(&self) -> Stack {
        let b = &self.b;
        let refs = b.mi.refs;
        let compound = refs[1] > 0;
        let mut s = Stack::default();
        let s = &mut s;
        s.global[0] = self.global_mv(refs[0]);
        if compound {
            s.global[1] = self.global_mv(refs[1]);
        }
        let mut above = self.scan_row(s, -1);
        let mut left = self.scan_col(s, -1);
        if b.w4.max(b.h4) <= 16 {
            above |= self.scan_point(s, -1, b.w4 as isize);
        }
        let close = above as usize + left as usize;
        let (nearest, news) = (s.count, s.news.min(1));
        for w in &mut s.weight[..nearest] {
            *w += NEAR;
        }
        if self.h.ref_mvs {
            let step = |n: usize| if n >= 16 { 4 } else { 2 };
            for dr in (0..b.h4.min(16)).step_by(step(b.h4)) {
                for dc in (0..b.w4.min(16)).step_by(step(b.w4)) {
                    self.temporal(s, dr, dc as isize);
                }
            }
            if (2..16).contains(&b.h4) && (2..16).contains(&b.w4) {
                let (row, col) = (b.row & 15, b.col & 15);
                if row + b.h4 < 16 {
                    if col >= 2 {
                        self.temporal(s, b.h4, -2);
                    }
                    if col + b.w4 < 16 {
                        self.temporal(s, b.h4, b.w4 as isize);
                    }
                }
                if col + b.w4 < 16 && row + b.h4 - 2 < 16 {
                    self.temporal(s, b.h4 - 2, b.w4 as isize);
                }
            }
        }
        above |= self.scan_point(s, -1, -1);
        above |= self.scan_row(s, -3);
        left |= self.scan_col(s, -3);
        if b.h4 > 1 {
            above |= self.scan_row(s, -5);
        }
        if b.w4 > 1 {
            left |= self.scan_col(s, -5);
        }
        let total = above as usize + left as usize;
        s.sort(0, nearest);
        s.sort(nearest, s.count);
        if s.count < 2 {
            self.extra_search(s, compound);
        }
        for v in &mut s.mv[..s.count] {
            for mv in &mut v[..1 + compound as usize] {
                *mv = self.clamp_mv(*mv);
            }
        }
        (s.new_ctx, s.ref_ctx) = match close {
            0 => (total.min(1), total),
            1 => (3 - news, 2 + total),
            _ => (5 - news, 5),
        };
        std::mem::take(s)
    }
    fn clamp_mv(&self, mv: Mv) -> Mv {
        let f = |v: i16, at: usize, n: usize, total: usize| {
            let border = 128 + n as i32 * 32;
            let low = -(at as i32 * 32) - border;
            let high = (total as i32 - n as i32 - at as i32) * 32 + border;
            (v as i32).max(low).min(high) as i16
        };
        let b = &self.b;
        Mv {
            y: f(mv.y, b.row, b.h4, self.h.mi_rows),
            x: f(mv.x, b.col, b.w4, self.h.mi_cols),
        }
    }
    fn extra_search(&self, s: &mut Stack, compound: bool) {
        let b = &self.b;
        let refs = b.mi.refs;
        let bias = |r: i8| self.h.sign_bias[r.max(0) as usize];
        let mut same = [[Mv::default(); 2]; 2];
        let mut other = [[Mv::default(); 2]; 2];
        let mut same_n = [0; 2];
        let mut other_n = [0; 2];
        let w4 = b.w4.min(16).min(self.h.mi_cols - b.col);
        let h4 = b.h4.min(16).min(self.h.mi_rows - b.row);
        let n = w4.min(h4);
        for pass in 0..2 {
            let mut i = 0;
            while i < n && s.count < 2 {
                let (row, col) = if pass == 0 {
                    (b.row as isize - 1, (b.col + i) as isize)
                } else {
                    ((b.row + i) as isize, b.col as isize - 1)
                };
                if !self.inside(row, col) {
                    break;
                }
                let c = self.at(row as usize, col as usize);
                for k in 0..2 {
                    let r = c.refs[k];
                    if r <= 0 {
                        continue;
                    }
                    let turned = |to: i8| {
                        if bias(r) != bias(to) {
                            c.mv[k].negate()
                        } else {
                            c.mv[k]
                        }
                    };
                    if compound {
                        for list in 0..2 {
                            if r == refs[list] && same_n[list] < 2 {
                                same[list][same_n[list]] = c.mv[k];
                                same_n[list] += 1;
                            } else if other_n[list] < 2 {
                                other[list][other_n[list]] = turned(refs[list]);
                                other_n[list] += 1;
                            }
                        }
                    } else {
                        let mv = [turned(refs[0]), Mv::default()];
                        if !s.mv[..s.count].contains(&mv) {
                            s.mv[s.count] = mv;
                            s.weight[s.count] = 2;
                            s.count += 1;
                        }
                    }
                }
                let size = c.size as usize;
                i += if pass == 0 { MI_W[size] } else { MI_H[size] } as usize;
            }
        }
        if compound {
            let mut both = [[Mv::default(); 2]; 2];
            for list in 0..2 {
                let found = same[list][..same_n[list]]
                    .iter()
                    .chain(&other[list][..other_n[list]])
                    .copied()
                    .chain([s.global[list]; 2]);
                for (v, mv) in both.iter_mut().zip(found) {
                    v[list] = mv;
                }
            }
            if s.count == 1 {
                s.mv[1] = both[(both[0] == s.mv[0]) as usize];
                s.weight[1] = 2;
            } else {
                s.mv[..2].copy_from_slice(&both);
                s.weight[..2].fill(2);
            }
            s.count = 2;
        } else {
            for v in &mut s.mv[s.count..2.max(s.count)] {
                v[0] = s.global[0];
            }
        }
    }
    pub fn overlappable(&self) -> bool {
        let b = &self.b;
        b.up && (b.col..self.h.mi_cols.min(b.col + b.w4))
            .step_by(2)
            .any(|c| self.at(b.row - 1, c | 1).refs[0] > 0)
            || b.left
                && (b.row..self.h.mi_rows.min(b.row + b.h4))
                    .step_by(2)
                    .any(|r| self.at(r | 1, b.col - 1).refs[0] > 0)
    }
    /// Positions of neighbours before and after motion, for local warping.
    pub fn warp_samples(&self) -> ([[i32; 4]; 8], usize) {
        let b = &self.b;
        let mut list = [[0; 4]; 8];
        let (mut count, mut scanned) = (0, 0);
        let (mut top_left, mut top_right) = (true, true);
        let mut add = |dr: isize, dc: isize| {
            let (row, col) = (b.row as isize + dr, b.col as isize + dc);
            if scanned >= 8 || !self.inside(row, col) {
                return;
            }
            let c = self.at(row as usize, col as usize);
            if !c.written() || c.refs != [b.mi.refs[0], -1] {
                return;
            }
            let (w, h) = (MI_W[c.size as usize] as i32, MI_H[c.size as usize] as i32);
            let y = ((row as i32 & !(h - 1)) * 4 + h * 2 - 1) * 8;
            let x = ((col as i32 & !(w - 1)) * 4 + w * 2 - 1) * 8;
            let (my, mx) = (c.mv[0].y as i32, c.mv[0].x as i32);
            let own = b.mi.mv[0];
            let limit = (b.w4.max(b.h4) as i32 * 4).clamp(16, 112);
            let valid = (my - own.y as i32).abs() + (mx - own.x as i32).abs() <= limit;
            scanned += 1;
            if valid || scanned == 1 {
                list[count] = [y, x, y + my, x + mx];
                count += valid as usize;
            }
        };
        if b.up {
            let n = MI_W[self.at(b.row - 1, b.col).size as usize] as usize;
            if b.w4 <= n {
                let off = b.col & (n - 1);
                top_left &= off == 0;
                top_right &= n - off <= b.w4;
                add(-1, 0);
            } else {
                let mut i = 0;
                while i < b.w4.min(self.h.mi_cols - b.col) {
                    let n = MI_W[self.at(b.row - 1, b.col + i).size as usize] as usize;
                    add(-1, i as isize);
                    i += n.min(b.w4);
                }
            }
        }
        if b.left {
            let n = MI_H[self.at(b.row, b.col - 1).size as usize] as usize;
            if b.h4 <= n {
                top_left &= b.row & (n - 1) == 0;
                add(0, -1);
            } else {
                let mut i = 0;
                while i < b.h4.min(self.h.mi_rows - b.row) {
                    let n = MI_H[self.at(b.row + i, b.col - 1).size as usize] as usize;
                    add(i as isize, -1);
                    i += n.min(b.h4);
                }
            }
        }
        if top_left {
            add(-1, -1);
        }
        if top_right && b.w4.max(b.h4) <= 16 {
            add(-1, b.w4 as isize);
        }
        if count == 0 && scanned > 0 {
            count = 1;
        }
        (list, count)
    }
}
