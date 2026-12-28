mod context;
mod filter;
mod intra;
mod motion;
mod params;
mod residual;
use super::{Media, avc::cabac::Reader, bits::Bits};
use context::*;
use params::*;
#[derive(Default, Clone, Copy)]
struct Cell {
    tu: usize,
    loss: bool,
    depth: usize,
    mode: usize,
    qp: i32,
    region: usize,
    skip: bool,
    mv: motion::Motion,
    edge: [bool; 2],
    coded: bool,
}
struct Plane {
    data: Vec<i32>,
    w: usize,
    h: usize,
    done: Vec<u32>,
    region: u32,
}
struct Picture {
    planes: [Plane; 3],
    grid: Vec<Cell>,
    cols: usize,
}
impl Picture {
    fn new(s: &Sequence) -> Self {
        Self {
            planes: std::array::from_fn(|i| {
                let d = if i == 0 { 1 } else { 2 };
                let w = s.w / d;
                let h = s.h / d;
                Plane {
                    data: vec![0; w * h],
                    region: 1,
                    done: vec![0; w * h / 16],
                    w,
                    h,
                }
            }),
            grid: vec![Cell::default(); s.w * s.h / 16],
            cols: s.w / 4,
        }
    }
    fn cell(&self, x: usize, y: usize) -> Cell {
        self.grid[y / 4 * self.cols + x / 4]
    }
    fn fill(&mut self, x: usize, y: usize, n: usize, mut f: impl FnMut(&mut Cell)) {
        for j in y / 4..((y + n) / 4).min(self.grid.len() / self.cols) {
            for cell in
                &mut self.grid[j * self.cols + x / 4..j * self.cols + ((x + n) / 4).min(self.cols)]
            {
                f(cell)
            }
        }
    }
    fn output(&self, m: &mut Media, s: &Sequence) -> Option<()> {
        let mut bytes = vec![];
        for (i, p) in self.planes.iter().enumerate() {
            let d = if i == 0 { 1 } else { 2 };
            for row in p.data.chunks_exact(p.w).take(s.height / d) {
                let row = &row[..s.width / d];
                if s.depth == 8 {
                    bytes.extend(row.iter().map(|&v| v as u8))
                } else {
                    bytes.extend(row.iter().flat_map(|&v| (v as u16).to_le_bytes()))
                }
            }
        }
        m.picture(&bytes, s.depth, crate::color::Chroma::C420, m.signal)
    }
}
#[derive(Default, Clone, Copy)]
struct Sao {
    kind: usize,
    offset: [i32; 4],
    start: usize,
}
#[derive(Clone, Copy, Default)]
struct BlockSettings {
    sao: [Sao; 3],
    region: usize,
    slice: usize,
    tile: usize,
    across: bool,
    disabled: bool,
    beta: i32,
    tc: i32,
}
struct Frame<'a> {
    region: usize,
    tile: usize,
    refs: &'a [(i32, Picture)],
    s: &'a Sequence,
    p: &'a Parameters,
    h: &'a Slice,
    pic: Picture,
    sao: Vec<BlockSettings>,
    qp: i32,
    prior: i32,
    delta: bool,
    loss: bool,
    small: bool,
    uv: usize,
    inter: bool,
}
fn chroma(qp: i32) -> i32 {
    if qp < 30 {
        qp
    } else if qp > 43 {
        qp.min(57) - 6
    } else {
        [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37][(qp - 30) as usize]
    }
}
impl Frame<'_> {
    fn sao(&mut self, r: &mut Reader, col: usize, row: usize, cols: usize) -> Option<()> {
        let k = row * cols + col;
        let mut values = [Sao::default(); 3];
        if self.h.sao.contains(&true) {
            if col > 0 && self.sao[k - 1].region == self.region && r.bin(SAOM)? != 0 {
                values = self.sao[k - 1].sao
            } else if row > 0 && self.sao[k - cols].region == self.region && r.bin(SAOM)? != 0 {
                values = self.sao[k - cols].sao
            } else {
                for i in 0..3 {
                    if !self.h.sao[i.min(1)] {
                        continue;
                    }
                    let mut v = if i == 2 { values[1] } else { Sao::default() };
                    if i < 2 && r.bin(SAOT)? != 0 {
                        v.kind = 1 + r.bypass()?
                    }
                    if v.kind == 0 {
                        continue;
                    }
                    for a in &mut v.offset {
                        *a = 0;
                        while *a < (1 << (self.s.depth - 5)) - 1 && r.bypass()? != 0 {
                            *a += 1
                        }
                    }
                    if v.kind == 1 {
                        for a in &mut v.offset {
                            if *a > 0 && r.bypass()? != 0 {
                                *a = -*a
                            }
                        }
                        v.start = r.raw(5)?
                    } else {
                        v.offset[2] *= -1;
                        v.offset[3] *= -1;
                        if i < 2 {
                            v.start = r.raw(2)?
                        }
                    }
                    values[i] = v
                }
            }
        }
        self.sao[k] = BlockSettings {
            sao: values,
            region: self.region,
            slice: self.h.first,
            tile: self.tile,
            across: self.h.across,
            disabled: self.h.disabled,
            beta: self.h.beta,
            tc: self.h.tc,
        };
        Some(())
    }
    fn qp_delta(&mut self, r: &mut Reader) -> Option<()> {
        let mut n = 0;
        while n < 5 && r.bin(QP + usize::from(n > 0))? != 0 {
            n += 1
        }
        if n == 5 {
            let mut k = 0;
            while r.bypass()? != 0 {
                k += 1;
                if k > 8 {
                    return None;
                }
            }
            n += (1 << k) - 1 + r.raw(k)? as i32;
        }
        if n != 0 && r.bypass()? != 0 {
            n = -n
        }
        let offset = (self.s.depth as i32 - 8) * 6;
        self.qp = (self.qp + n + offset).rem_euclid(52 + offset) - offset;
        self.delta = true;
        Some(())
    }
    fn unit(
        &mut self,
        r: &mut Reader,
        x: usize,
        y: usize,
        l: usize,
        c: usize,
        flag: bool,
        mode: usize,
    ) -> Option<()> {
        let n = 1 << l;
        let depth = self.s.depth;
        let p = &mut self.pic.planes[c];
        if !self.inter {
            intra::predict(p, x, y, n, mode, depth, c == 0, self.s.smoothing)
        }
        if flag {
            let skip =
                !self.loss && self.p.skip && l == 2 && r.bin(TSKIP + usize::from(c > 0))? != 0;
            let mut coeff = residual::read(
                r,
                l,
                c > 0,
                if self.inter { 0 } else { mode },
                self.p.hide && !self.loss,
            )?;
            if !self.loss {
                let offset = (depth as i32 - 8) * 6;
                let q = if c == 0 {
                    self.qp
                } else {
                    chroma(self.qp + self.h.chroma[c - 1])
                };
                coeff = residual::inverse(
                    coeff,
                    l,
                    (q + offset).clamp(0, 63) as usize,
                    !self.inter && l == 2 && c == 0,
                    skip,
                    depth,
                    self.p
                        .scaling
                        .as_ref()
                        .or(self.s.scaling.as_ref())
                        .map(|sc| {
                            sc.0[l - 2][if l == 5 {
                                self.inter as usize
                            } else {
                                3 * self.inter as usize + c
                            }]
                            .as_slice()
                        }),
                )
            }
            for (i, a) in coeff.iter().enumerate() {
                let k = (y + i / n) * p.w + x + i % n;
                p.data[k] = (p.data[k] + a).clamp(0, (1 << depth) - 1)
            }
        }
        for j in y / 4..(y + n) / 4 {
            p.done[j * (p.w / 4) + x / 4..j * (p.w / 4) + (x + n) / 4].fill(p.region)
        }
        Some(())
    }
    fn transform(
        &mut self,
        r: &mut Reader,
        x: usize,
        y: usize,
        l: usize,
        d: usize,
        mut uv: [bool; 2],
    ) -> Option<()> {
        let split = if l > self.s.max_t || self.small && d == 0 {
            true
        } else {
            l > self.s.min_t
                && d < self.s.max_split[usize::from(!self.inter)] + self.small as usize
                && r.bin(TSPLIT + 5 - l)? != 0
        };
        if l > 2 {
            for f in &mut uv {
                if *f {
                    *f = r.bin(CHROMA + d)? != 0
                }
            }
        }
        if split {
            for i in 0..4 {
                self.transform(
                    r,
                    x + i % 2 * (1 << (l - 1)),
                    y + i / 2 * (1 << (l - 1)),
                    l - 1,
                    d + 1,
                    uv,
                )?
            }
            return Some(());
        }
        let flag =
            self.inter && d == 0 && !uv[0] && !uv[1] || r.bin(LUMA + usize::from(d == 0))? != 0;
        if !self.delta && self.p.qdepth.is_some() && (flag || uv.contains(&true)) {
            self.qp_delta(r)?
        }
        self.pic.fill(x, y, 1 << l, |c| {
            c.tu = 1 << l;
            c.coded = flag;
            c.loss = self.loss
        });
        let mode = self.pic.cell(x, y).mode;
        self.unit(r, x, y, l, 0, flag, mode)?;
        if l > 2 || x % 8 == 4 && y % 8 == 4 {
            for c in 1..3 {
                self.unit(
                    r,
                    (x & !7) / 2,
                    (y & !7) / 2,
                    l.saturating_sub(1).max(2),
                    c,
                    uv[c - 1],
                    self.uv,
                )?
            }
        }
        Some(())
    }
    fn tree(&mut self, r: &mut Reader, x: usize, y: usize, l: usize) -> Option<()> {
        let n = 1 << l;
        let s = self.s;
        if x >= s.w || y >= s.h {
            return Some(());
        }
        let depth = s.ctb - l;
        let left = if x > 0 && self.pic.cell(x - 1, y).region == self.region {
            self.pic.cell(x - 1, y)
        } else {
            Cell::default()
        };
        let up = if y > 0 && self.pic.cell(x, y - 1).region == self.region {
            self.pic.cell(x, y - 1)
        } else {
            Cell::default()
        };
        let split = l > s.min
            && (x + n > s.w
                || y + n > s.h
                || r.bin(SPLIT + usize::from(left.depth > depth) + usize::from(up.depth > depth))?
                    != 0);
        let group = self.p.qdepth.unwrap_or(0);
        if depth <= group {
            self.delta = false;
            let mask = (1 << s.ctb) - 1;
            let a = if x & mask == 0 { self.prior } else { left.qp };
            let b = if y & mask == 0 { self.prior } else { up.qp };
            self.qp = (a + b + 1) >> 1
        }
        if split {
            for i in 0..4 {
                self.tree(r, x + i % 2 * (n / 2), y + i / 2 * (n / 2), l - 1)?
            }
        } else {
            self.pic.fill(x, y, n, |c| c.region = self.region);
            self.loss = self.p.loss && r.bin(LOSS)? != 0;
            let skip = self.h.kind != 2
                && r.bin(SKIP + usize::from(left.skip) + usize::from(up.skip))? != 0;
            self.inter = skip || self.h.kind != 2 && r.bin(PRED)? == 0;
            if self.inter {
                self.inter_block(r, x, y, l, skip)?
            } else {
                self.small = l == s.min && r.bin(PART)? == 0;
                self.uv = intra::modes(r, &mut self.pic, x, y, n, self.small, 1 << s.ctb)?;
                self.transform(r, x, y, l, 0, [true; 2])?;
            }
            self.pic.fill(x, y, n, |c| {
                c.depth = depth;
                c.qp = self.qp;
                c.region = self.region
            });
        }
        if depth == group || !split && depth < group {
            self.prior = self.qp;
        }
        Some(())
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    partial: Option<(Picture, Vec<BlockSettings>, usize, i32, usize)>,
    s: Option<Sequence>,
    p: Option<Parameters>,
    prev: i32,
    refs: Vec<(i32, Picture)>,
    pub poc: i32,
}
impl Decoder {
    pub fn nal(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        if b.len() < 2 || b[0] & 129 != 0 || b[1] & 248 != 0 {
            return None;
        }
        let ty = (b[0] >> 1) as usize & 63;
        if ty > 31 && !matches!(ty, 33 | 34) {
            return Some(());
        }
        let mut raw = vec![];
        let mut zeros = 0;
        let mut removed = vec![];
        for (i, &v) in b[2..].iter().enumerate() {
            if zeros == 2 && v == 3 {
                zeros = 0;
                removed.push(i);
                continue;
            }
            raw.push(v);
            if v == 0 { zeros += 1 } else { zeros = 0 }
        }
        let mut bits = Bits::new(&raw);
        if ty == 33 {
            self.s = Some(Sequence::parse(&mut bits)?);
            return Some(());
        }
        if ty == 34 {
            self.p = Some(Parameters::parse(&mut bits)?);
            return Some(());
        }
        let s = self.s.as_ref()?;
        let p = self.p.as_ref()?;
        if m.w != 0 && (m.w, m.h) != (s.width, s.height) {
            return None;
        }
        m.dimensions(s.width, s.height, if m.fps == 1. { s.fps } else { m.fps })?;
        let h = Slice::parse(&mut bits, ty, s, p, self.prev)?;
        if b[1] & 7 == 1 {
            self.prev = h.poc
        }
        self.poc = h.poc;
        if matches!(ty, 19 | 20) {
            self.refs.clear()
        }
        self.refs.retain(|(poc, pic)| {
            h.keep.contains(poc) && pic.planes[0].w == s.w && pic.planes[0].h == s.h
        });
        if (self.refs.len() + 1) * s.w * s.h * 12 > crate::LIMIT {
            return None;
        }
        let n = 1 << s.ctb;
        let cols = s.w.div_ceil(n);
        let rows = s.h.div_ceil(n);
        let layout = match &p.tiles {
            Some(t) => t.layout(cols, rows)?,
            None => vec![[0, cols, 0, rows]],
        };
        let (pic, sao) = if h.first == 0 {
            if self.partial.is_some() {
                return None;
            }
            (Picture::new(s), vec![BlockSettings::default(); cols * rows])
        } else {
            let (prev, sao, kind, poc, next) = self.partial.take()?;
            if kind != ty
                || poc != h.poc
                || next != h.first
                || sao.len() != cols * rows
                || prev.planes[0].w != s.w
                || prev.planes[0].h != s.h
            {
                return None;
            }
            (prev, sao)
        };
        let mut frame = Frame {
            region: 0,
            tile: 0,
            refs: &self.refs,
            s,
            p,
            h: &h,
            pic,
            sao,
            qp: h.qp,
            prior: h.qp,
            delta: false,
            loss: false,
            small: false,
            uv: 0,
            inter: false,
        };
        let mut at = bits.pos / 8;
        let mut bytestream = at;
        for &skip in &removed {
            if skip <= bytestream {
                bytestream += 1
            }
        }
        let mut saved = None;
        let mut r = Reader::hevc(bits, h.qp, &INIT[h.init], None)?;
        // Tile scan order differs from raster order. Slice addresses and
        // filter lookups use raster addresses, entry points use byte offsets.
        let (sx, sy) = (h.first % cols, h.first / cols);
        let start = layout
            .iter()
            .position(|&[a, b, c, d]| (a..b).contains(&sx) && (c..d).contains(&sy))?;
        let mut offsets = h.offsets.iter();
        'picture: for (tile, &[left, right, top, bottom]) in layout.iter().enumerate().skip(start) {
            frame.tile = tile;
            frame.region = 1 + if tile == start {
                h.first
            } else {
                top * cols + left
            };
            for plane in &mut frame.pic.planes {
                plane.region = frame.region as u32
            }
            let y0 = if tile == start { sy } else { top };
            for row in y0..bottom {
                let first = tile == start && row == y0;
                if !first && (row == top || p.sync) {
                    bytestream += offsets.next()?;
                    at = bytestream - removed.partition_point(|&x| x < bytestream);
                    r = Reader::hevc(
                        Bits::new(raw.get(at..)?),
                        h.qp,
                        &INIT[h.init],
                        if row == top { None } else { saved.as_deref() },
                    )?;
                    frame.prior = h.qp;
                }
                saved = None;
                for col in (if first { sx } else { left })..right {
                    if frame.sao[row * cols + col].region != 0 {
                        return None;
                    }
                    frame.sao(&mut r, col, row, cols)?;
                    frame.tree(&mut r, col * n, row * n, s.ctb)?;
                    if col == left + 1 && p.sync && (!first || sx == left) {
                        saved = Some(r.contexts().to_vec())
                    }
                    let last = col + 1 == right && row + 1 == bottom && tile + 1 == layout.len();
                    if r.terminate()? {
                        if offsets.next().is_some() {
                            return None;
                        }
                        if last {
                            break 'picture;
                        }
                        let next = if col + 1 < right {
                            row * cols + col + 1
                        } else if row + 1 < bottom {
                            (row + 1) * cols + left
                        } else {
                            let t = layout.get(tile + 1)?;
                            t[2] * cols + t[0]
                        };
                        self.partial = Some((frame.pic, frame.sao, ty, h.poc, next));
                        return Some(());
                    }
                    if last {
                        return None;
                    }
                }
            }
        }
        if frame.sao.iter().any(|v| v.region == 0) {
            return None;
        }
        filter::apply(&mut frame);
        frame.pic.output(m, s)?;
        if ty >= 16 || ty % 2 != 0 {
            let pic = frame.pic;
            self.refs.push((h.poc, pic))
        }
        Some(())
    }
}
pub fn annex(m: &mut Media, b: &[u8]) -> Option<()> {
    let mut d = Decoder::default();
    let mut order = vec![];
    let mut group = 0;
    let mut add = |data: &[u8]| {
        let n = m.frames.len();
        d.nal(m, data)?;
        if m.frames.len() > n {
            if d.poc == 0 {
                group = n
            }
            order.push((group, d.poc))
        }
        Some(())
    };
    let mut pos = None;
    for (i, w) in b.windows(3).enumerate() {
        if w == [0, 0, 1] {
            if let Some(start) = pos {
                add(b.get(start..i)?)?
            }
            pos = Some(i + 3)
        }
    }
    add(b.get(pos?..)?)?;
    if d.partial.is_some() {
        return None;
    }
    let mut sorted = order
        .into_iter()
        .zip(std::mem::take(&mut m.frames))
        .collect::<Vec<_>>();
    sorted.sort_by_key(|x| x.0);
    m.frames = sorted.into_iter().map(|x| x.1).collect();
    (!m.frames.is_empty()).then_some(())
}

// ISO/IEC 14496-15 HEVCDecoderConfigurationRecord and length-prefixed NAL units.
impl Decoder {
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if *b.first()? != 1 {
            return None;
        }
        let size = (b.get(21)? & 3) as usize + 1;
        let mut bytes = b.get(23..)?;
        for _ in 0..b[22] {
            let count = u16::from_be_bytes(bytes.get(1..3)?.try_into().ok()?);
            bytes = &bytes[3..];
            for _ in 0..count {
                let len = u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?) as usize;
                let unit = bytes.get(2..2 + len)?;
                if *unit.first()? & 64 == 0 {
                    return None;
                }
                self.nal(m, unit)?;
                bytes = &bytes[2 + len..];
            }
        }
        Some(size)
    }
    pub fn packet(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        if size == 0 {
            let mut start = 0;
            for (i, v) in b.windows(3).enumerate() {
                if v == [0, 0, 1] {
                    self.nal(m, b.get(start..i)?)?;
                    start = i + 3
                }
            }
            self.nal(m, b.get(start..)?)?
        } else {
            while !b.is_empty() {
                let len = b
                    .get(..size)?
                    .iter()
                    .fold(0usize, |a, &v| 256 * a + v as usize);
                self.nal(m, b.get(size..size + len)?)?;
                b = &b[size + len..];
            }
        }
        (m.frames.len() == before + 1 && self.partial.is_none()).then_some(())
    }
}
