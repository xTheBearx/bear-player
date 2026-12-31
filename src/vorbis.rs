// Xiph Vorbis I. Bits are packed least-significant first. Each codeword
// follows its path from the root, in the order assigned by the setup header.
use crate::{LIMIT, Media, Pcm, aac, le, mix};
use std::f64::consts::FRAC_PI_2;
struct Input<'a>(&'a [u8], usize);
fn ilog(n: usize) -> usize {
    (usize::BITS - n.leading_zeros()) as usize
}
impl Input<'_> {
    fn get(&mut self, n: usize) -> Option<usize> {
        if n > 32 || self.1 + n > self.0.len() * 8 {
            return None;
        }
        let mut v = 0;
        let mut used = 0;
        while used < n {
            let shift = self.1 % 8;
            let take = (8 - shift).min(n - used);
            v |= ((self.0[self.1 / 8] as usize >> shift) & ((1 << take) - 1)) << used;
            used += take;
            self.1 += take;
        }
        Some(v)
    }
    fn bit(&mut self) -> Option<bool> {
        Some(self.get(1)? != 0)
    }
    fn float(&mut self) -> Option<f64> {
        let v = self.get(32)?;
        Some(
            (v & 0x1fffff) as f64
                * 2f64.powi(((v >> 21) & 1023) as i32 - 788)
                * if v >> 31 != 0 { -1. } else { 1. },
        )
    }
}
struct Book {
    nodes: Vec<[i32; 2]>,
    dim: usize,
    values: Vec<f64>,
}
impl Book {
    fn read(b: &mut Input, budget: &mut usize) -> Option<Self> {
        if b.get(24)? != 0x564342 {
            return None;
        }
        let dim = b.get(16)?;
        let count = b.get(24)?;
        if dim == 0 || dim > 4096 || count == 0 || count > 1 << 20 {
            return None;
        }
        *budget = budget.checked_sub(count * 16)?;
        let mut lengths = Vec::with_capacity(count);
        if b.bit()? {
            let mut length = b.get(5)? + 1;
            while lengths.len() < count {
                if length > 32 {
                    return None;
                }
                let n = b.get(ilog(count - lengths.len()))?;
                if lengths.len() + n > count {
                    return None;
                }
                lengths.resize(lengths.len() + n, length);
                length += 1;
            }
        } else {
            let sparse = b.bit()?;
            for _ in 0..count {
                lengths.push(if !sparse || b.bit()? {
                    1 + b.get(5)?
                } else {
                    0
                })
            }
        }
        let mut nodes = vec![[0; 2]];
        let mut free = [None; 33];
        free[0] = Some(0usize);
        for (symbol, n) in lengths.into_iter().enumerate() {
            if n == 0 {
                continue;
            }
            let depth = (0..=n).rev().find(|&i| free[i].is_some())?;
            let mut code = free[depth].take()?;
            for j in depth + 1..=n {
                code *= 2;
                free[j] = Some(code + 1)
            }
            let mut at = 0;
            for k in (0..n).rev() {
                let side = (code >> k) & 1;
                if k == 0 {
                    nodes[at][side] = -(symbol as i32) - 1
                } else {
                    if nodes[at][side] == 0 {
                        if nodes.len() > count + 32 {
                            return None;
                        }
                        nodes[at][side] = nodes.len() as i32;
                        nodes.push([0; 2])
                    }
                    at = nodes[at][side] as usize;
                }
            }
        }
        let mut values = vec![];
        let kind = b.get(4)?;
        if kind > 2 {
            return None;
        }
        if kind > 0 {
            *budget = budget.checked_sub(count * dim * 8)?;
            let min = b.float()?;
            let step = b.float()?;
            let width = 1 + b.get(4)?;
            let seq = b.bit()?;
            let size = if kind == 1 {
                let mut n = 1;
                while (n + 1usize)
                    .checked_pow(dim as u32)
                    .is_some_and(|x| x <= count)
                {
                    n += 1
                }
                n
            } else {
                count * dim
            };
            let q = (0..size)
                .map(|_| b.get(width))
                .collect::<Option<Vec<_>>>()?;
            for i in 0..count {
                let mut idx = i;
                let mut carry = 0.;
                for j in 0..dim {
                    let k = if kind == 1 {
                        let k = idx % size;
                        idx /= size;
                        k
                    } else {
                        i * dim + j
                    };
                    let x = q[k] as f64 * step + min + carry;
                    if !x.is_finite() {
                        return None;
                    }
                    values.push(x);
                    if seq {
                        carry = x
                    }
                }
            }
        }
        Some(Self { nodes, dim, values })
    }
    fn symbol(&self, b: &mut Input) -> Option<usize> {
        let mut node = 0;
        loop {
            let v = self.nodes[node][b.get(1)?];
            if v == 0 {
                return None;
            }
            if v < 0 {
                return Some((-v - 1) as usize);
            }
            node = v as usize;
        }
    }
    fn vector(&self, b: &mut Input) -> Option<&[f64]> {
        let start = self.symbol(b)? * self.dim;
        self.values.get(start..start + self.dim)
    }
}
struct Class {
    dim: usize,
    sub: usize,
    master: usize,
    books: Vec<usize>,
}
enum Floor {
    Line(Segments),
    Spectral(Lsp),
}
// Floor type 0: line spectral pairs over a Bark-scaled frequency axis.
struct Lsp {
    order: usize,
    rate: f64,
    map: usize,
    bits: usize,
    offset: f64,
    books: Vec<usize>,
}
impl Lsp {
    fn read(b: &mut Input) -> Option<Self> {
        let f = Self {
            order: b.get(8)?,
            rate: b.get(16)? as f64,
            map: b.get(16)?,
            bits: b.get(6)?,
            offset: b.get(8)? as f64,
            books: (0..=b.get(4)?)
                .map(|_| b.get(8))
                .collect::<Option<Vec<_>>>()?,
        };
        (f.order > 0 && f.rate > 0. && f.map > 0 && f.bits <= 32).then_some(f)
    }
    fn curve(&self, b: &mut Input, books: &[Book], n: usize) -> Option<Option<Vec<f64>>> {
        let amplitude = b.get(self.bits)?;
        if amplitude == 0 {
            return Some(None);
        }
        let book = books.get(*self.books.get(b.get(ilog(self.books.len()))?)?)?;
        let mut pairs: Vec<f64> = Vec::with_capacity(self.order + book.dim);
        while pairs.len() < self.order {
            let base = pairs.last().copied().unwrap_or(0.);
            pairs.extend(book.vector(b)?.iter().map(|v| v + base));
        }
        let pairs: Vec<_> = pairs[..self.order].iter().map(|v| v.cos()).collect();
        let bark = |x: f64| {
            13.1 * (0.00074 * x).atan() + 2.24 * (0.0000000185 * x * x).atan() + 0.0001 * x
        };
        let top = (1u64 << self.bits) as f64 - 1.;
        let mut out = Vec::with_capacity(n);
        let mut last = (usize::MAX, 0.);
        for i in 0..n {
            let z = bark(self.rate * i as f64 / (2 * n) as f64) * self.map as f64
                / bark(self.rate / 2.);
            let k = (z as usize).min(self.map - 1);
            if k != last.0 {
                let w = (std::f64::consts::PI * k as f64 / self.map as f64).cos();
                let product = |first: usize| -> f64 {
                    pairs[first..]
                        .iter()
                        .step_by(2)
                        .map(|c| 4. * (c - w) * (c - w))
                        .product()
                };
                let odd = if self.order > 1 { product(1) } else { 1. };
                let (p, q) = if self.order % 2 == 1 {
                    ((1. - w * w) * odd, product(0) / 4.)
                } else {
                    ((1. - w) / 2. * odd, (1. + w) / 2. * product(0))
                };
                let level = amplitude as f64 * self.offset / (top * (p + q).sqrt()) - self.offset;
                last = (k, (0.11512925 * level).exp());
            }
            out.push(last.1);
        }
        Some(Some(out))
    }
}
impl Floor {
    fn read(b: &mut Input) -> Option<Self> {
        Some(match b.get(16)? {
            0 => Self::Spectral(Lsp::read(b)?),
            1 => Self::Line(Segments::read(b)?),
            _ => return None,
        })
    }
    fn curve(&self, b: &mut Input, books: &[Book], n: usize) -> Option<Option<Vec<f64>>> {
        match self {
            Self::Line(f) => f.curve(b, books, n),
            Self::Spectral(f) => f.curve(b, books, n),
        }
    }
}
struct Segments {
    parts: Vec<usize>,
    classes: Vec<Class>,
    x: Vec<usize>,
    mult: usize,
}
impl Segments {
    fn read(b: &mut Input) -> Option<Self> {
        let parts = (0..b.get(5)?)
            .map(|_| b.get(4))
            .collect::<Option<Vec<_>>>()?;
        let mut classes = vec![];
        for _ in 0..parts.iter().max().map_or(0, |i| i + 1) {
            let dim = b.get(3)? + 1;
            let sub = b.get(2)?;
            let master = if sub > 0 { b.get(8)? } else { 0 };
            let books = (0..1 << sub)
                .map(|_| b.get(8))
                .collect::<Option<Vec<_>>>()?;
            classes.push(Class {
                dim,
                sub,
                master,
                books,
            })
        }
        let mult = b.get(2)? + 1;
        let width = b.get(4)?;
        let mut x = vec![0, 1 << width];
        for &p in &parts {
            for _ in 0..classes[p].dim {
                let v = b.get(width)?;
                if x.contains(&v) || x.len() == 65 {
                    return None;
                }
                x.push(v)
            }
        }
        Some(Self {
            parts,
            classes,
            x,
            mult,
        })
    }
    fn curve(&self, b: &mut Input, books: &[Book], n: usize) -> Option<Option<Vec<f64>>> {
        if !b.bit()? {
            return Some(None);
        }
        let range = [256, 128, 86, 64][self.mult - 1];
        let width = ilog(range - 1);
        let mut y = vec![b.get(width)? as i32, b.get(width)? as i32];
        for &p in &self.parts {
            let c = &self.classes[p];
            let mut code = if c.sub == 0 {
                0
            } else {
                books.get(c.master)?.symbol(b)?
            };
            for _ in 0..c.dim {
                let k = c.books[code & (c.books.len() - 1)];
                code >>= c.sub;
                y.push(if k == 0 {
                    0
                } else {
                    books.get(k - 1)?.symbol(b)? as i32
                });
            }
        }
        let x = &self.x;
        let mut on = vec![false; x.len()];
        on[0] = true;
        on[1] = true;
        for i in 2..x.len() {
            let lo = (0..i).filter(|&j| x[j] < x[i]).max_by_key(|&j| x[j])?;
            let hi = (0..i).filter(|&j| x[j] > x[i]).min_by_key(|&j| x[j])?;
            let pred = y[lo] + (y[hi] - y[lo]) * (x[i] - x[lo]) as i32 / (x[hi] - x[lo]) as i32;
            let l = pred;
            let h = range as i32 - pred;
            let v = y[i];
            if v != 0 {
                on[lo] = true;
                on[hi] = true;
                on[i] = true
            }
            y[i] = if v >= 2 * l.min(h) {
                if h > l {
                    pred + v - l
                } else {
                    pred - v + h - 1
                }
            } else if v % 2 == 1 {
                pred - (v + 1) / 2
            } else {
                pred + v / 2
            };
            if !(0..range as i32).contains(&y[i]) {
                return None;
            }
        }
        let mut order = (0..x.len()).filter(|&i| on[i]).collect::<Vec<_>>();
        order.sort_by_key(|&i| x[i]);
        let mut result = vec![];
        let gain = |v: i32| 10f64.powf((v - 255) as f64 * 7. / 256.);
        for pair in order.windows(2) {
            let (i, j) = (pair[0], pair[1]);
            let a = y[i] * self.mult as i32;
            let d = y[j] * self.mult as i32 - a;
            for k in x[i]..x[j].min(n) {
                result.push(gain(a + d * (k - x[i]) as i32 / (x[j] - x[i]) as i32))
            }
        }
        result.resize(n, gain(y[1] * self.mult as i32));
        Some(Some(result))
    }
}
struct Residue {
    kind: usize,
    begin: usize,
    end: usize,
    size: usize,
    class: usize,
    passes: Vec<[Option<usize>; 8]>,
}
impl Residue {
    fn read(b: &mut Input) -> Option<Self> {
        let kind = b.get(16)?;
        if kind > 2 {
            return None;
        }
        let begin = b.get(24)?;
        let end = b.get(24)?;
        let size = b.get(24)? + 1;
        let classes = b.get(6)? + 1;
        let class = b.get(8)?;
        let mut flags = vec![];
        for _ in 0..classes {
            let low = b.get(3)?;
            flags.push(low | if b.bit()? { b.get(5)? << 3 } else { 0 })
        }
        let mut passes = vec![];
        for f in flags {
            let mut row = [None; 8];
            for j in 0..8 {
                if f & (1 << j) != 0 {
                    row[j] = Some(b.get(8)?)
                }
            }
            passes.push(row)
        }
        Some(Self {
            kind,
            begin,
            end,
            size,
            class,
            passes,
        })
    }
    fn add(
        &self,
        b: &mut Input,
        books: &[Book],
        out: &mut [Vec<f64>],
        ids: &[usize],
        used: &[bool],
    ) -> Option<()> {
        if !ids.iter().any(|&i| used[i]) {
            return Some(());
        }
        let joined = self.kind == 2;
        let active = if joined {
            vec![0]
        } else {
            ids.iter().copied().filter(|&i| used[i]).collect()
        };
        let n = out[0].len() * if joined { ids.len() } else { 1 };
        let parts = self.end.min(n).saturating_sub(self.begin) / self.size;
        let phrase = books.get(self.class)?;
        let mut cats = vec![vec![0; parts]; active.len()];
        for pass in 0..8 {
            for group in (0..parts).step_by(phrase.dim) {
                if pass == 0 {
                    for row in &mut cats {
                        let mut v = phrase.symbol(b)?;
                        for j in (0..phrase.dim).rev() {
                            if group + j < parts {
                                row[group + j] = v % self.passes.len()
                            }
                            v /= self.passes.len();
                        }
                    }
                }
                for i in group..parts.min(group + phrase.dim) {
                    let base = self.begin + self.size * i;
                    for (r, &ch) in active.iter().enumerate() {
                        let Some(k) = self.passes[cats[r][i]][pass] else {
                            continue;
                        };
                        let book = books.get(k)?;
                        let steps = self.size / book.dim;
                        if steps * book.dim != self.size {
                            return None;
                        }
                        for j in 0..steps {
                            for (t, &v) in book.vector(b)?.iter().enumerate() {
                                let index = base
                                    + if self.kind == 0 {
                                        t * steps + j
                                    } else {
                                        j * book.dim + t
                                    };
                                if joined {
                                    out[ids[index % ids.len()]][index / ids.len()] += v
                                } else {
                                    out[ch][index] += v
                                }
                            }
                        }
                    }
                }
            }
        }
        Some(())
    }
}
struct Mapping {
    pair: Vec<(usize, usize)>,
    mux: Vec<usize>,
    sub: Vec<(usize, usize)>,
}
pub(super) struct Decoder {
    sizes: [usize; 2],
    speakers: Vec<mix::Gains>,
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    maps: Vec<Mapping>,
    modes: Vec<(bool, usize)>,
    previous: Vec<Vec<f64>>,
}
impl Decoder {
    /// Headers as MKV and other containers store them: laced together.
    pub(super) fn private(data: &[u8]) -> Option<(Self, u32)> {
        let mut s = data.strip_prefix(&[2])?;
        let mut lace = || {
            let mut sum = 0usize;
            loop {
                let (v, rest) = s.split_first()?;
                s = rest;
                sum += *v as usize;
                if *v != 255 {
                    return Some(sum);
                }
            }
        };
        let a = lace()?;
        let b = lace()?;
        if !s.get(a..a + b)?.starts_with(b"\x03vorbis") {
            return None;
        }
        let mut m = Media::default();
        let d = Self::new(&s[..a], &s[a + b..], &mut m)?;
        Some((d, m.rate))
    }
    /// Block size of an audio packet from its first byte. Each packet yields
    /// a quarter of its own and the previous size, the first one nothing.
    pub(super) fn block(&self, first: u8) -> Option<usize> {
        if first & 1 != 0 {
            return None;
        }
        let mode = (first as usize >> 1) & ((1 << ilog(self.modes.len() - 1)) - 1);
        Some(self.sizes[self.modes.get(mode)?.0 as usize])
    }
    pub(super) fn reset(&mut self) {
        self.previous.clear()
    }
    pub(super) fn new(head: &[u8], setup: &[u8], m: &mut Media) -> Option<Self> {
        if !head.starts_with(b"\x01vorbis") || le(head, 7)? != 0 || head.get(29)? & 1 == 0 {
            return None;
        }
        let channels = head[11] as usize;
        let speakers = mix::weights(mix::vorbis_order(channels));
        if channels == 0 || speakers.is_empty() {
            return None;
        }
        let sizes = [1 << (head[28] & 15), 1 << (head[28] >> 4)];
        if sizes[0] < 64 || sizes[1] > 8192 || sizes[0] > sizes[1] {
            return None;
        }
        m.rate = le(head, 12)? as u32;
        if !(1..=384000).contains(&m.rate) {
            return None;
        }
        let mut b = Input(setup.strip_prefix(b"\x05vorbis")?, 0);
        let mut books = vec![];
        let mut budget = 64 << 20;
        for _ in 0..=b.get(8)? {
            books.push(Book::read(&mut b, &mut budget)?)
        }
        for _ in 0..=b.get(6)? {
            if b.get(16)? != 0 {
                return None;
            }
        }
        let mut floors = vec![];
        for _ in 0..=b.get(6)? {
            floors.push(Floor::read(&mut b)?)
        }
        let mut residues = vec![];
        for _ in 0..=b.get(6)? {
            residues.push(Residue::read(&mut b)?)
        }
        let mut maps = vec![];
        for _ in 0..=b.get(6)? {
            if b.get(16)? != 0 {
                return None;
            }
            let count = if b.bit()? { b.get(4)? + 1 } else { 1 };
            let mut pair = vec![];
            if b.bit()? {
                for _ in 0..=b.get(8)? {
                    let a = b.get(ilog(channels - 1))?;
                    let z = b.get(ilog(channels - 1))?;
                    if a == z || a.max(z) >= channels {
                        return None;
                    }
                    pair.push((a, z))
                }
            }
            if b.get(2)? != 0 {
                return None;
            }
            let mut mux = vec![];
            for _ in 0..channels {
                mux.push(if count > 1 { b.get(4)? } else { 0 })
            }
            let mut sub = vec![];
            for _ in 0..count {
                b.get(8)?;
                sub.push((b.get(8)?, b.get(8)?))
            }
            maps.push(Mapping { pair, mux, sub })
        }
        let mut modes = vec![];
        for _ in 0..=b.get(6)? {
            let long = b.bit()?;
            if b.get(32)? != 0 {
                return None;
            }
            modes.push((long, b.get(8)?))
        }
        if !b.bit()? {
            return None;
        }
        Some(Self {
            sizes,
            speakers,
            books,
            floors,
            residues,
            maps,
            modes,
            previous: vec![],
        })
    }
    pub(super) fn packet(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let mut b = Input(data, 0);
        if b.bit()? {
            return None;
        }
        let &(long, mapping) = self.modes.get(b.get(ilog(self.modes.len() - 1))?)?;
        let map = self.maps.get(mapping)?;
        let n = self.sizes[long as usize];
        let left = if long && !b.bit()? { self.sizes[0] } else { n };
        let right = if long && !b.bit()? { self.sizes[0] } else { n };
        let mut curves = vec![];
        let mut used = vec![];
        for &s in &map.mux {
            // A packet may end early. What is missing then counts as silence.
            let floor = self
                .floors
                .get(map.sub.get(s)?.0)?
                .curve(&mut b, &self.books, n / 2)
                .flatten();
            used.push(floor.is_some());
            curves.push(floor)
        }
        for &(a, z) in &map.pair {
            if used[a] || used[z] {
                used[a] = true;
                used[z] = true
            }
        }
        let mut coeff = vec![vec![0.; n / 2]; self.speakers.len()];
        for (s, &(_, r)) in map.sub.iter().enumerate() {
            let ids = (0..self.speakers.len())
                .filter(|&i| map.mux[i] == s)
                .collect::<Vec<_>>();
            if self
                .residues
                .get(r)?
                .add(&mut b, &self.books, &mut coeff, &ids, &used)
                .is_none()
            {
                break;
            }
        }
        for &(a, z) in map.pair.iter().rev() {
            for j in 0..n / 2 {
                let (mag, ang) = (coeff[a][j], coeff[z][j]);
                let other = if mag > 0. {
                    mag - ang.abs()
                } else {
                    mag + ang.abs()
                };
                (coeff[a][j], coeff[z][j]) = if ang > 0. { (mag, other) } else { (other, mag) };
            }
        }
        let mut block = vec![];
        for (ch, curve) in coeff.iter_mut().zip(curves) {
            if let Some(curve) = curve {
                for (x, v) in ch.iter_mut().zip(curve) {
                    *x *= v * (n / 2) as f64
                }
            } else {
                ch.fill(0.)
            }
            let mut y = aac::inverse(ch);
            for (i, v) in y.iter_mut().enumerate() {
                let (k, w) = if i < n / 2 {
                    (i, left)
                } else {
                    (n - 1 - i, right)
                };
                let start = (n - w) / 4;
                if k < start {
                    *v = 0.
                } else if k < start + w / 2 {
                    *v *= (FRAC_PI_2
                        * (FRAC_PI_2 * (2 * k - 2 * start + 1) as f64 / w as f64)
                            .sin()
                            .powi(2))
                    .sin()
                }
            }
            block.push(y)
        }
        if !self.previous.is_empty() {
            let old = self.previous[0].len();
            let len = (old + n) / 4;
            if out.len() + len > LIMIT / 8 {
                return None;
            }
            let mut all = Vec::with_capacity(len);
            for i in 0..len {
                let mut frame = mix::Gains::default();
                for (c, w) in self.speakers.iter().enumerate() {
                    let a = self.previous[c].get(i + old / 2).copied().unwrap_or(0.);
                    let z = (i + n / 2).checked_sub(len).map_or(0., |k| block[c][k]);
                    let v = (a + z) as f32;
                    if !v.is_finite() {
                        return None;
                    }
                    for (sum, w) in frame.iter_mut().zip(w) {
                        *sum += v * w
                    }
                }
                all.push(frame)
            }
            out.add(mix::wide(&self.speakers), all)
        }
        self.previous = block;
        Some(())
    }
}
use std::io::{Cursor, Read, Seek, SeekFrom};
pub(super) struct Track {
    // A chained file holds several logical streams, each with its own setup
    // and the index of its first packet.
    links: Vec<(usize, Decoder)>,
    offsets: Vec<(u64, usize)>,
    // Only packets straddling Ogg page boundaries need secondary ranges.
    splits: std::collections::BTreeMap<usize, Vec<(u64, usize)>>,
    ends: Vec<usize>,
    last: usize,
    base: usize,
    pub(super) samples: usize,
    /// Granule position at the start, and the first packet after a gap.
    zero: Option<u64>,
    resumed: Option<usize>,
}
impl Track {
    fn new(decoder: Decoder) -> Self {
        Self {
            links: vec![(0, decoder)],
            offsets: vec![],
            splits: Default::default(),
            ends: vec![],
            last: 0,
            base: 0,
            samples: 0,
            zero: None,
            resumed: None,
        }
    }
    pub(super) fn add(&mut self, offset: (u64, usize), first: u8) -> Option<()> {
        if self.offsets.len() >= 4_000_000 || offset.1 > 16 << 20 {
            return None;
        }
        let n = self.links.last()?.1.block(first)?;
        if self.last != 0 {
            self.samples += (self.last + n) / 4
        }
        self.ends.push(self.samples);
        self.last = n;
        self.offsets.push(offset);
        Some(())
    }
    /// Fill a gap with silence once a position after it is known.
    fn place(&mut self, granule: u64) {
        let have = (self.samples - self.base) as u64;
        let Some(zero) = self.zero else {
            self.zero = Some(granule.saturating_sub(have));
            return;
        };
        let missing = granule.saturating_sub(zero).saturating_sub(have) as usize;
        let Some(at) = self.resumed.take().filter(|_| missing > 0) else {
            return;
        };
        let start = self.ends[..at].last().copied().unwrap_or(0);
        let Some(steps) = silence(missing, start) else {
            return;
        };
        for end in &mut self.ends[at..] {
            *end += missing
        }
        self.samples += missing;
        let later = self.splits.split_off(&at);
        self.splits
            .extend(later.into_iter().map(|(k, v)| (k + steps.len(), v)));
        self.offsets.splice(at..at, steps.iter().map(|_| (0, 0)));
        self.ends.splice(at..at, steps);
    }
    // The final granule position of a complete stream trims its last packet.
    fn finish(&mut self, granule: Option<u64>) {
        let first = self.links.last().map_or(0, |l| l.0);
        if let Some(n) = granule.and_then(|n| usize::try_from(n).ok()) {
            self.samples = self.samples.min(self.base.saturating_add(n));
            for end in &mut self.ends[first..] {
                *end = self.samples.min(*end)
            }
        }
        self.base = self.samples;
        self.last = 0;
        self.zero = None;
        self.resumed = None;
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if start >= end || end > self.samples {
            return None;
        }
        let i = self.ends.partition_point(|&x| x <= start).checked_sub(1)?;
        for link in &mut self.links {
            link.1.reset();
        }
        m.samples.clear();
        m.origin = start;
        let mut packet = vec![];
        for j in i..self.offsets.len() {
            crate::index::active()?;
            if self.offsets[j].1 == 0 {
                // Silence in place of missing packets.
                for link in &mut self.links {
                    link.1.reset()
                }
                m.samples.resize(self.ends[j] - self.ends[i]);
                if self.ends[j] >= end {
                    break;
                }
                continue;
            }
            packet.clear();
            for &(pos, n) in
                std::iter::once(&self.offsets[j]).chain(self.splits.get(&j).into_iter().flatten())
            {
                r.seek(SeekFrom::Start(pos)).ok()?;
                let p = packet.len();
                packet.resize(p + n, 0);
                r.read_exact(&mut packet[p..]).ok()?;
            }
            let k = self.links.partition_point(|l| l.0 <= j) - 1;
            let expected = self.ends[j] - self.ends[i];
            if self.links[k].1.packet(&packet, &mut m.samples).is_none() {
                if !m.recovery {
                    return None;
                }
                m.recovered += 1;
            }
            // Silence replaces a damaged packet and its missing overlap.
            m.samples.resize(expected);
            if self.ends[j] >= end {
                break;
            }
        }
        m.samples.remove_front(start - self.ends[i]);
        m.samples.truncate(end - start);
        (m.samples.len() == end - start).then_some(())
    }
    pub(super) fn ogg<R: Read + Seek>(m: &mut Media, r: &mut R) -> Option<Self> {
        let mut ident = vec![];
        let mut track: Option<Self> = None;
        let mut scratch = Media::default();
        scan_ogg(r, |event| {
            match event {
                Ogg::Packet(0, packet, _) => {
                    if !packet.starts_with(b"\x01vorbis") {
                        return None;
                    }
                    ident = packet.to_vec()
                }
                Ogg::Packet(1, packet, _) => {
                    if !packet.starts_with(b"\x03vorbis") {
                        return None;
                    }
                }
                Ogg::Packet(2, packet, _) => match &mut track {
                    None => track = Some(Self::new(Decoder::new(&ident, packet, m)?)),
                    Some(t) => {
                        let next = Decoder::new(&ident, packet, &mut scratch)?;
                        if scratch.rate != m.rate {
                            return None;
                        }
                        t.links.push((t.offsets.len(), next));
                    }
                },
                Ogg::Packet(_, packet, ranges) => {
                    let t = track.as_mut()?;
                    let Some(&first) = packet.first() else {
                        return Some(());
                    };
                    let at = t.offsets.len();
                    if t.add(*ranges.first()?, first).is_some() && ranges.len() > 1 {
                        t.splits.insert(at, ranges[1..].to_vec());
                    }
                }
                Ogg::Gap => {
                    if let Some(t) = &mut track {
                        t.resumed = Some(t.offsets.len());
                        t.last = 0
                    }
                }
                Ogg::Position(n) => {
                    if let Some(t) = &mut track {
                        t.place(n)
                    }
                }
                Ogg::End(granule) => {
                    if let Some(t) = &mut track {
                        t.finish(granule)
                    }
                }
            }
            Some(())
        });
        track.filter(|t| t.samples > 0)
    }
}
/// Ends of silent stretches which fill a gap of any plausible length.
pub(super) fn silence(missing: usize, start: usize) -> Option<Vec<usize>> {
    const STEP: usize = 1 << 15;
    (missing < 1 << 33).then(|| {
        (1..=missing.div_ceil(STEP))
            .map(|k| start + (k * STEP).min(missing))
            .collect()
    })
}
pub(super) enum Ogg<'a> {
    /// Packet number within its logical stream, data and file ranges.
    Packet(usize, &'a [u8], &'a [(u64, usize)]),
    /// Pages are missing here.
    Gap,
    /// Granule position after the packets so far, given for the first ones
    /// and those that follow a gap.
    Position(u64),
    /// Last granule position if the stream was closed properly.
    End(Option<u64>),
}
static CRC: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| {
        (0..8).fold((i as u32) << 24, |c, _| {
            c << 1 ^ if c >> 31 != 0 { 0x04c11db7 } else { 0 }
        })
    })
});
/// Checksum of a page, whose own field counts as zero.
pub(super) fn sum(page: &[u8]) -> u32 {
    page.iter().enumerate().fold(0u32, |c, (i, &v)| {
        let v = if (22..26).contains(&i) { 0 } else { v };
        c << 8 ^ CRC[((c >> 24) as u8 ^ v) as usize]
    })
}
// Visit the packets of the first logical stream and of any streams chained
// after it. Other multiplexed streams and damaged pages are passed over and a
// missing end of stream is accepted, so partial downloads stay playable.
pub(super) fn scan_ogg<R: Read + Seek>(
    r: &mut R,
    mut visit: impl FnMut(Ogg) -> Option<()>,
) -> Option<()> {
    let len = r.seek(SeekFrom::End(0)).ok()?;
    let mut serial = None;
    let mut seq = None;
    let mut pos = 0;
    let mut packet = vec![];
    let mut ranges = vec![];
    let mut count = 0;
    let mut open = false;
    let mut gap = false;
    while pos + 27 <= len {
        crate::index::active()?;
        r.seek(SeekFrom::Start(pos)).ok()?;
        let mut page = vec![0; 27];
        r.read_exact(&mut page).ok()?;
        if !page.starts_with(b"OggS\0") {
            if pos == 0 {
                return None;
            }
            // Look for the next capture pattern.
            let n = (len - pos - 1).min(65536) as usize;
            let mut rest = vec![0; n];
            r.seek(SeekFrom::Start(pos + 1)).ok()?;
            r.read_exact(&mut rest).ok()?;
            pos += match rest.windows(4).position(|w| w == b"OggS") {
                Some(i) => 1 + i as u64,
                None => n.saturating_sub(3).max(1) as u64,
            };
            seq = None;
            continue;
        }
        let offset = 27 + page[26] as usize;
        page.resize(offset, 0);
        if r.read_exact(&mut page[27..]).is_err() {
            break;
        }
        let size = offset + page[27..].iter().map(|&v| v as usize).sum::<usize>();
        page.resize(size, 0);
        if r.read_exact(&mut page[offset..]).is_err() {
            break;
        }
        if sum(&page) != le(&page, 22)? as u32 {
            pos += 4;
            continue;
        }
        let id = le(&page, 14)?;
        // Leave video, text and index streams to their own readers.
        let known = |head: &[u8]| head.starts_with(b"\x01vorbis") || head.starts_with(b"OpusHead");
        if page[5] & 2 != 0 && !open && known(&page[offset..]) {
            serial = Some(id);
            open = true;
            count = 0;
            seq = None;
            packet.clear();
            ranges.clear();
        }
        if serial != Some(id) || !open {
            pos += size as u64;
            continue;
        }
        let number = le(&page, 18)?;
        let joined = seq == Some(number) && page[5] & 1 != 0;
        if !joined {
            packet.clear();
            ranges.clear();
        }
        if count > 0 && seq != Some(number) {
            gap = true;
            visit(Ogg::Gap)?
        }
        gap |= count == 0;
        seq = Some(number.wrapping_add(1));
        // The first packet continues one whose beginning was lost.
        let mut orphan = page[5] & 1 != 0 && packet.is_empty();
        let mut p = offset;
        let mut start = p;
        for &v in &page[27..offset] {
            p += v as usize;
            if v == 255 && p < size {
                continue;
            }
            if start < p {
                ranges.push((pos + start as u64, p - start));
                packet.extend_from_slice(&page[start..p])
            }
            start = p;
            if packet.len() > 16 << 20 {
                return None;
            }
            if v == 255 {
                continue;
            }
            if !std::mem::take(&mut orphan) {
                visit(Ogg::Packet(count, &packet, &ranges))?;
                count += 1;
            }
            packet.clear();
            ranges.clear();
        }
        pos += size as u64;
        let n = u64::from_le_bytes(page[6..14].try_into().ok()?);
        // Headers end pages whose position is zero.
        if gap && n != 0 && n != u64::MAX {
            gap = false;
            visit(Ogg::Position(n))?
        }
        if page[5] & 4 != 0 {
            open = false;
            visit(Ogg::End((n != u64::MAX).then_some(n)))?;
        }
    }
    if open {
        visit(Ogg::End(None))?;
    }
    serial.map(|_| ())
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = Cursor::new(data);
    let mut t = Track::ogg(m, &mut r)?;
    if t.samples > LIMIT / 8 {
        return None;
    }
    t.load(&mut r, m, 0, t.samples)
}

#[cfg(test)]
mod tests;
