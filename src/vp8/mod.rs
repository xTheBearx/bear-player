// VP8 frame syntax, RFC 6386. The first partition carries modes and
// probability updates. Residual readers alternate by macroblock row.
mod filter;
mod motion;
use std::sync::Arc;
mod predict;
mod residual;
mod tables;
use super::*;
use tables::*;
struct Bool<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    value: u32,
}
impl<'a> Bool<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self {
            data,
            pos: 8,
            range: 255,
            value: *data.first()? as u32,
        })
    }
    fn bit(&mut self, p: u8) -> Option<bool> {
        let cut = 1 + ((self.range - 1) * p as u32 >> 8);
        let yes = self.value >= cut;
        if yes {
            self.value -= cut;
            self.range -= cut
        } else {
            self.range = cut
        }
        while self.range < 128 {
            self.range *= 2;
            if self.pos >= self.data.len() * 8 + 8 {
                return None;
            }
            self.value = self.value * 2
                + ((self.data.get(self.pos / 8).copied().unwrap_or(0) >> (7 - self.pos % 8)) & 1)
                    as u32;
            self.pos += 1
        }
        Some(yes)
    }
    fn flag(&mut self) -> Option<bool> {
        self.bit(128)
    }
    fn take(&mut self, n: usize) -> Option<usize> {
        let mut x = 0;
        for _ in 0..n {
            x = x * 2 + self.flag()? as usize
        }
        Some(x)
    }
    fn signed(&mut self, n: usize) -> Option<i32> {
        let x = self.take(n)? as i32;
        Some(if self.flag()? { -x } else { x })
    }
    fn tree(&mut self, t: &[i8], p: &[u8]) -> Option<usize> {
        let mut i = 0;
        loop {
            let v = t[i + self.bit(p[i / 2])? as usize];
            if v <= 0 {
                return Some((-v) as usize);
            }
            i = v as usize
        }
    }
}
#[derive(Clone, Default)]
struct Mb {
    reference: usize,
    mv: [motion::Mv; 16],
    segment: usize,
    skip: bool,
    mode: usize,
    uv: usize,
    b: [usize; 16],
    level: i32,
    inner: bool,
}
impl Mb {
    fn small(&self) -> bool {
        matches!(self.mode, 4 | 9)
    }
}
struct Plane {
    stride: usize,
    data: Vec<u8>,
}
struct Picture([Plane; 3]);
impl Picture {
    fn new(w: usize, h: usize) -> Self {
        Self(std::array::from_fn(|i| {
            let n = if i == 0 { 16 } else { 8 };
            Plane {
                stride: w * n,
                data: vec![0; w * h * n * n],
            }
        }))
    }
    fn output(&self, m: &mut Media) -> Option<()> {
        let mut bytes = Vec::new();
        for (i, p) in self.0.iter().enumerate() {
            let d = if i == 0 { 1 } else { 2 };
            for row in p.data.chunks_exact(p.stride).take(m.h.div_ceil(d)) {
                bytes.extend_from_slice(&row[..m.w.div_ceil(d)])
            }
        }
        m.planar(&bytes, m.signal, 0)
    }
}
pub(crate) struct Decoder {
    context: motion::Context,
    refs: [Option<Arc<Picture>>; 3],
    probs: [u8; 1056],
    seg: [[i32; 4]; 2],
    absolute: bool,
    adjust: [i32; 8],
    map: Vec<usize>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            context: Default::default(),
            refs: Default::default(),
            probs: COEFF,
            seg: [[0; 4]; 2],
            absolute: false,
            adjust: [0; 8],
            map: vec![],
        }
    }
}
impl Decoder {
    pub(crate) fn frame(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        let tag = le(b, 0)? & 0xffffff;
        let key = tag & 1 == 0;
        if tag & 14 > 6 {
            return None;
        }
        if key {
            if b.get(3..6)? != [157, 1, 42] {
                return None;
            }
            *self = Self::default();
            let w = u16::from_le_bytes(b.get(6..8)?.try_into().ok()?) as usize & 16383;
            let h = u16::from_le_bytes(b.get(8..10)?.try_into().ok()?) as usize & 16383;
            if m.w != 0 && (w, h) != (m.w, m.h) {
                return None;
            }
            m.dimensions(w, h, m.fps)?;
        } else if self.refs[0].is_none() {
            return None;
        }
        let (cols, rows) = (m.w.div_ceil(16), m.h.div_ceil(16));
        let size = (tag >> 5) as usize;
        let data = b.get(if key { 10 } else { 3 }..)?;
        let mut r = Bool::new(data.get(..size)?)?;
        if key {
            r.take(2)?;
        }
        let segmented = r.flag()?;
        let mut update = false;
        let mut segprob = [255; 3];
        self.map.resize(cols * rows, 0);
        if segmented {
            update = r.flag()?;
            if r.flag()? {
                self.absolute = r.flag()?;
                for i in 0..2 {
                    for v in &mut self.seg[i] {
                        *v = if r.flag()? { r.signed(7 - i)? } else { 0 }
                    }
                }
            }
            if update {
                for p in &mut segprob {
                    if r.flag()? {
                        *p = r.take(8)? as u8
                    }
                }
            }
        }
        let simple = r.flag()?;
        let level = r.take(6)? as i32;
        let sharp = r.take(3)? as i32;
        let adjust = r.flag()?;
        if adjust && r.flag()? {
            for v in &mut self.adjust {
                if r.flag()? {
                    *v = r.signed(6)?
                }
            }
        }
        let count = 1 << r.take(2)?;
        let mut rest = data.get(size + 3 * (count - 1)..)?;
        let mut parts = Vec::new();
        for i in 0..count {
            let n = if i + 1 == count {
                rest.len()
            } else {
                le(data, size + i * 3)? as usize & 0xffffff
            };
            parts.push(Bool::new(rest.get(..n)?)?);
            rest = &rest[n..]
        }
        let quant = r.take(7)? as i32;
        let mut delta = [0; 5];
        for v in &mut delta {
            if r.flag()? {
                *v = r.signed(4)?
            }
        }
        let mut refresh = [true; 3];
        let mut copy = [0; 3];
        if !key {
            refresh[1] = r.flag()?;
            refresh[2] = r.flag()?;
            for k in 1..3 {
                if !refresh[k] {
                    copy[k] = r.take(2)?
                }
            }
            self.context.bias[2] = r.flag()?;
            self.context.bias[3] = r.flag()?;
        }
        let keep = r.flag()?;
        if !key {
            refresh[0] = r.flag()?
        }
        let prev = self.context.clone();
        let old = self.probs;
        for (p, u) in self.probs.iter_mut().zip(UPDATE) {
            if r.bit(u)? {
                *p = r.take(8)? as u8
            }
        }
        let skip = if r.flag()? {
            Some(r.take(8)? as u8)
        } else {
            None
        };
        if !key {
            self.context.header(&mut r)?
        }
        let mut blocks = vec![Mb::default(); cols * rows];
        let mut above = vec![0; cols * 4];
        let mut pic = Picture::new(cols, rows);
        let mut top = vec![residual::Edge::default(); cols];
        for y in 0..rows {
            let mut left = [0; 4];
            let mut edge = residual::Edge::default();
            for x in 0..cols {
                let index = y * cols + x;
                let (before, rest) = blocks.split_at_mut(index);
                let mb = &mut rest[0];
                if update {
                    self.map[index] = r.tree(&[2, 4, 0, -1, -2, -3], &segprob)?
                }
                mb.segment = self.map[index];
                if let Some(p) = skip {
                    mb.skip = r.bit(p)?
                }
                if !key && r.bit(self.context.choice[0])? {
                    self.context.modes(&mut r, mb, before, cols, rows)?
                } else {
                    mb.mode = if key {
                        r.tree(&[-4, 2, 4, 6, 0, -2, -3, -1], &[145, 156, 163, 128])?
                    } else {
                        r.tree(&[0, 2, 4, 6, -2, -3, -1, -4], &self.context.y)?
                    };
                    for i in 0..16 {
                        let a = &mut above[x * 4 + i % 4];
                        let l = &mut left[i / 4];
                        let b = if mb.small() {
                            let start = (*a * 10 + *l) * 9;
                            r.tree(
                                &[
                                    0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8,
                                    -9,
                                ],
                                if key {
                                    &KF[start..]
                                } else {
                                    &[120, 90, 79, 133, 87, 85, 80, 111, 151]
                                },
                            )?
                        } else {
                            mb.mode
                        };
                        mb.b[i] = b;
                        *a = b;
                        *l = b;
                    }
                    mb.uv = r.tree(
                        &[0, 2, -2, 4, -3, -1],
                        if key {
                            &[142, 114, 183]
                        } else {
                            &self.context.uv
                        },
                    )?;
                }
                let param = |base: i32, j: usize| {
                    if !segmented {
                        base
                    } else {
                        self.seg[j][mb.segment] + if self.absolute { 0 } else { base }
                    }
                };
                mb.level = (param(level, 1).clamp(0, 63)
                    + if adjust {
                        self.adjust[mb.reference]
                            + match mb.mode {
                                4 => self.adjust[4],
                                5 => self.adjust[5],
                                6..=8 => self.adjust[6],
                                9 => self.adjust[7],
                                _ => 0,
                            }
                    } else {
                        0
                    })
                .clamp(0, 63);
                let (coeff, any) = residual::reconstruct(
                    &mut parts[y % count],
                    self,
                    mb,
                    &mut top[x],
                    &mut edge,
                    param(quant, 0).clamp(0, 127),
                    delta,
                )?;
                mb.inner = any || mb.small();
                for (i, p) in pic.0.iter_mut().enumerate() {
                    let (n, start, mode) = if i == 0 {
                        (16, 0, mb.mode)
                    } else {
                        (8, 12 + 4 * i, mb.uv)
                    };
                    if mb.reference == 0 && mode != 4 {
                        predict::intra(p, x * n, y * n, n, mode)
                    }
                    for j in 0..n * n / 16 {
                        let xx = x * n + 4 * (j % (n / 4));
                        let yy = y * n + 4 * (j / (n / 4));
                        if mb.reference != 0 {
                            motion::inter(
                                p,
                                &self.refs[mb.reference - 1].as_ref()?.0[i],
                                xx,
                                yy,
                                mb,
                                j,
                                n,
                                (tag >> 1) & 7,
                            )
                        } else if mode == 4 {
                            predict::intra(p, xx, yy, 4, mb.b[j])
                        }
                        for k in 0..16 {
                            let at = (yy + k / 4) * p.stride + xx + k % 4;
                            p.data[at] = predict::clip(p.data[at] as i32 + coeff[start + j][k])
                        }
                    }
                }
            }
        }
        if !keep {
            self.context = prev;
            self.probs = old
        }
        if level != 0 {
            for (i, mb) in blocks.iter().enumerate() {
                for (j, p) in pic.0.iter_mut().enumerate() {
                    let n = if j == 0 { 16 } else { 8 };
                    filter::apply(p, i % cols * n, i / cols * n, n, mb, simple, sharp, key)
                }
            }
        }
        for k in [2, 1] {
            match copy[k] {
                1 => self.refs[k] = self.refs[0].clone(),
                2 => self.refs[k] = self.refs[3 - k].clone(),
                _ => (),
            }
        }
        let pic = Arc::new(pic);
        for (slot, update) in self.refs.iter_mut().zip(refresh) {
            if update {
                *slot = Some(pic.clone())
            }
        }
        if tag & 16 != 0 {
            pic.output(m)?
        }
        Some(())
    }
}
