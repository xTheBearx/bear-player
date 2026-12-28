// Xiph Vorbis I. Bits are packed least-significant first. Each codeword
// follows its path from the root, in the order assigned by the setup header.
use crate::{LIMIT, Media, aac, le};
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
struct Floor {
    parts: Vec<usize>,
    classes: Vec<Class>,
    x: Vec<usize>,
    mult: usize,
}
impl Floor {
    fn read(b: &mut Input) -> Option<Self> {
        if b.get(16)? != 1 {
            return None;
        }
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
    channels: usize,
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    maps: Vec<Mapping>,
    modes: Vec<(bool, usize)>,
    previous: Vec<Vec<f64>>,
}
impl Decoder {
    pub(super) fn new(head: &[u8], setup: &[u8], m: &mut Media) -> Option<Self> {
        if !head.starts_with(b"\x01vorbis") || le(head, 7)? != 0 || head.get(29)? & 1 == 0 {
            return None;
        }
        let channels = head[11] as usize;
        if !(1..=2).contains(&channels) {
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
                    if a == z {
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
            channels,
            books,
            floors,
            residues,
            maps,
            modes,
            previous: vec![],
        })
    }
    pub(super) fn packet(&mut self, data: &[u8], out: &mut Vec<[f32; 2]>) -> Option<()> {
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
            let floor = self
                .floors
                .get(map.sub.get(s)?.0)?
                .curve(&mut b, &self.books, n / 2)?;
            used.push(floor.is_some());
            curves.push(floor)
        }
        for &(a, z) in &map.pair {
            if used[a] || used[z] {
                used[a] = true;
                used[z] = true
            }
        }
        let mut coeff = vec![vec![0.; n / 2]; self.channels];
        for (s, &(_, r)) in map.sub.iter().enumerate() {
            let ids = (0..self.channels)
                .filter(|&i| map.mux[i] == s)
                .collect::<Vec<_>>();
            self.residues
                .get(r)?
                .add(&mut b, &self.books, &mut coeff, &ids, &used)?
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
            for i in 0..len {
                let mut frame = [0.; 2];
                for c in 0..self.channels {
                    let a = self.previous[c].get(i + old / 2).copied().unwrap_or(0.);
                    let z = (i + n / 2).checked_sub(len).map_or(0., |k| block[c][k]);
                    frame[c] = (a + z) as f32;
                    if !frame[c].is_finite() {
                        return None;
                    }
                }
                if self.channels == 1 {
                    frame[1] = frame[0]
                }
                out.push(frame)
            }
        }
        self.previous = block;
        Some(())
    }
}
use std::io::{Cursor, Read, Seek, SeekFrom};
pub(super) struct Track {
    decoder: Decoder,
    offsets: Vec<(u64, usize)>,
    // Only packets straddling Ogg page boundaries need secondary ranges.
    splits: std::collections::BTreeMap<usize, Vec<(u64, usize)>>,
    ends: Vec<usize>,
    last: usize,
    pub(super) samples: usize,
}
impl Track {
    fn new(decoder: Decoder) -> Self {
        Self {
            decoder,
            offsets: vec![],
            splits: Default::default(),
            ends: vec![],
            last: 0,
            samples: 0,
        }
    }
    pub(super) fn private(data: &[u8], m: &mut Media) -> Option<Self> {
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
        Some(Self::new(Decoder::new(&s[..a], &s[a + b..], m)?))
    }
    pub(super) fn add(&mut self, offset: (u64, usize), first: u8) -> Option<()> {
        if self.offsets.len() >= 4_000_000 || offset.1 > 16 << 20 || first & 1 != 0 {
            return None;
        }
        let flag = self
            .decoder
            .modes
            .get((first as usize >> 1) & ((1 << ilog(self.decoder.modes.len() - 1)) - 1))?
            .0;
        let n = self.decoder.sizes[flag as usize];
        if self.last != 0 {
            self.samples += (self.last + n) / 4
        }
        self.ends.push(self.samples);
        self.last = n;
        self.offsets.push(offset);
        Some(())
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
        self.decoder.previous.clear();
        m.samples.clear();
        m.origin = start;
        let mut packet = vec![];
        for j in i..self.offsets.len() {
            crate::index::active()?;
            packet.clear();
            for &(pos, n) in
                std::iter::once(&self.offsets[j]).chain(self.splits.get(&j).into_iter().flatten())
            {
                r.seek(SeekFrom::Start(pos)).ok()?;
                let p = packet.len();
                packet.resize(p + n, 0);
                r.read_exact(&mut packet[p..]).ok()?;
            }
            self.decoder.packet(&packet, &mut m.samples)?;
            if self.ends[j] >= end {
                break;
            }
        }
        m.samples.drain(..start - self.ends[i]);
        m.samples.truncate(end - start);
        (m.samples.len() == end - start).then_some(())
    }
    pub(super) fn ogg<R: Read + Seek>(m: &mut Media, r: &mut R) -> Option<Self> {
        let len = r.seek(SeekFrom::End(0)).ok()?;
        r.rewind().ok()?;
        let mut serial = None;
        let mut seq = 0;
        let mut pos = 0;
        let mut packet = vec![];
        let mut ranges = vec![];
        let mut ident = vec![];
        let mut track: Option<Self> = None;
        let mut count = 0;
        while pos < len {
            crate::index::active()?;
            let mut page = vec![0; 27];
            r.read_exact(&mut page).ok()?;
            if !page.starts_with(b"OggS\0")
                || *serial.get_or_insert(le(&page, 14)?) != le(&page, 14)?
                || le(&page, 18)? != seq
                || (page[5] & 1 != 0) != (!packet.is_empty())
            {
                return None;
            }
            seq += 1;
            let offset = 27 + page[26] as usize;
            page.resize(offset, 0);
            r.read_exact(&mut page[27..]).ok()?;
            let size = offset + page[27..].iter().map(|&v| v as usize).sum::<usize>();
            page.resize(size, 0);
            r.read_exact(&mut page[offset..]).ok()?;
            let mut crc = 0u32;
            for (i, &v) in page.iter().enumerate() {
                if !(22..26).contains(&i) {
                    crc ^= (v as u32) << 24
                }
                for _ in 0..8 {
                    crc = crc << 1 ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 }
                }
            }
            if crc != le(&page, 22)? as u32 {
                return None;
            }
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
                match count {
                    0 => {
                        if !packet.starts_with(b"\x01vorbis") {
                            return None;
                        }
                        ident = packet.clone()
                    }
                    1 => {
                        if !packet.starts_with(b"\x03vorbis") {
                            return None;
                        }
                    }
                    2 => track = Some(Self::new(Decoder::new(&ident, &packet, m)?)),
                    _ => {
                        let t = track.as_mut()?;
                        if ranges.len() > 1 {
                            t.splits.insert(t.offsets.len(), ranges[1..].to_vec());
                        }
                        t.add(*ranges.first()?, *packet.first()?)?;
                    }
                }
                packet.clear();
                ranges.clear();
                count += 1;
            }
            pos += size as u64;
            if page[5] & 4 != 0 {
                let mut t = track?;
                let n = u64::from_le_bytes(page[6..14].try_into().ok()?);
                if pos != len || !packet.is_empty() || n == 0 || n > t.samples as u64 {
                    return None;
                }
                t.samples = n as usize;
                return Some(t);
            }
        }
        None
    }
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = Cursor::new(data);
    let mut t = Track::ogg(m, &mut r)?;
    if t.samples > LIMIT / 8 {
        return None;
    }
    t.load(&mut r, m, 0, t.samples)
}
