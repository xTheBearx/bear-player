// ISO/IEC 11172-2 and H.262 frame pictures. Books 79..88 encode Annex B
// tables B.14, B.15, B.9, B.10 (absolute), B.12, B.13, B.1 and B.2..4.
use crate::{
    Media,
    bits::Bits,
    jpeg::{Z, basis, transform},
};
const ALT: [usize; 64] = [
    0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49, 41, 33, 26, 18, 3, 11, 4, 12, 19,
    27, 34, 42, 50, 58, 35, 43, 51, 59, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 52, 60, 37, 45, 53,
    61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
];
const DEFAULT: [i32; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];
#[derive(Default)]
struct Params {
    second: bool,
    kind: usize,
    precision: usize,
    nonlinear: bool,
    alternate: bool,
    table: bool,
    full: [bool; 2],
    codes: [[usize; 2]; 2],
    frame_motion: bool,
    conceal: bool,
}
pub(super) struct Decoder {
    p: Params,
    matrix: [[i32; 64]; 2],
    basis: [[f32; 8]; 8],
    width: usize,
    height: usize,
    refs: [Vec<u8>; 2],
    current: Vec<u8>,
    filled: Vec<bool>,
    direct: bool,
}
impl Params {
    fn scale(&self, b: &mut Bits) -> Option<i32> {
        let x = b.get(5)?;
        if x == 0 {
            return None;
        }
        Some(if self.nonlinear {
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48,
                52, 56, 64, 72, 80, 88, 96, 104, 112,
            ][x]
        } else {
            x as i32 * 2
        })
    }
    fn mv(&self, b: &mut Bits, d: usize, v: &mut [i32; 2]) -> Option<()> {
        for (axis, m) in v.iter_mut().enumerate() {
            let f = self.codes[d][axis];
            if !(1..=9).contains(&f) {
                return None;
            }
            let c = b.code(82)? as i32;
            if c != 0 {
                let neg = b.flag()?;
                let a = ((c - 1) << (f - 1)) + b.get(f - 1)? as i32 + 1;
                let lim = 16 << (f - 1);
                *m = (*m + if neg { -a } else { a } + lim).rem_euclid(2 * lim) - lim;
            }
        }
        Some(())
    }
}
impl Decoder {
    fn block(
        &self,
        b: &mut Bits,
        intra: bool,
        component: usize,
        dc: &mut i32,
        q: i32,
    ) -> Option<[f32; 64]> {
        let mut coef = [0.; 64];
        let mut pos = 0;
        let p = &self.p;
        if intra {
            let n = b.code(83 + usize::from(component != 0))?;
            if n != 0 {
                let raw = b.get(n)? as i32;
                *dc += if raw < (1 << (n - 1)) {
                    raw + 1 - (1 << n)
                } else {
                    raw
                };
            }
            coef[0] = (*dc << (3 - p.precision)).clamp(-2048, 2047) as f32;
            pos = 1;
        }
        let mut parity = coef[0] as i32;
        loop {
            let code = if pos == 0 && b.clone().flag()? {
                b.skip(1)?;
                1
            } else {
                b.code(79 + usize::from(intra && p.table))?
            };
            if code == 0 {
                break;
            }
            let level = if code == 2048 {
                pos += b.get(6)?;
                if p.second {
                    let v = b.get(12)? as i32;
                    (v ^ 2048) - 2048
                } else {
                    match b.get(8)? {
                        0 => b.get(8)? as i32,
                        128 => b.get(8)? as i32 - 256,
                        x => x as i8 as i32,
                    }
                }
            } else {
                pos += code >> 6;
                (code & 63) as i32 * if b.flag()? { -1 } else { 1 }
            };
            if level == 0 || level == -2048 {
                return None;
            }
            let i = *(if p.alternate { &ALT } else { &Z }).get(pos)?;
            let quant = self.matrix[usize::from(!intra)][i] * q;
            let mut v = (level * 2 + if intra { 0 } else { level.signum() }) * quant / 32;
            if !p.second && v & 1 == 0 {
                v -= v.signum()
            }
            v = v.clamp(-2048, 2047);
            coef[i] = v as f32;
            parity ^= v;
            pos += 1;
        }
        if p.second && parity & 1 == 0 {
            coef[63] = (coef[63] as i32 ^ 1) as f32
        }
        Some(transform(coef, &self.basis))
    }
    fn reconstruct(
        &mut self,
        mb: usize,
        mode: usize,
        mv: [[i32; 2]; 2],
        field: bool,
        block: usize,
        residual: Option<[f32; 64]>,
    ) -> Option<()> {
        let plane = block.saturating_sub(3);
        let sub = usize::from(plane > 0);
        let (w, h) = (self.width >> sub, self.height >> sub);
        let base = if sub == 0 { 0 } else { w * h * (3 + plane) };
        let step = if field && sub == 0 { 2 } else { 1 };
        let x0 =
            (mb % (self.width / 16)) * (16 >> sub) + if sub == 0 { 8 * (block % 2) } else { 0 };
        let y0 = (mb / (self.width / 16)) * (16 >> sub)
            + if sub == 0 {
                (block / 2) * if field { 1 } else { 8 }
            } else {
                0
            };
        for y in 0..8 {
            for x in 0..8 {
                let mut sum = 0;
                let mut count = 0;
                for d in 0..2 {
                    if mode & (8 >> d) == 0 {
                        continue;
                    }
                    let r = &self.refs[if self.p.kind == 3 { d } else { 1 }];
                    if r.is_empty() {
                        return None;
                    }
                    let coord = |a: usize, z: usize| {
                        2 * z as i32 + (mv[d][a] << usize::from(self.p.full[d])) / (1 << sub)
                    };
                    let sx = coord(0, x0 + x);
                    let sy = coord(1, y0 + step * y);
                    let get = |i: i32, j: i32| {
                        r[base
                            + (j >> 1).clamp(0, h as i32 - 1) as usize * w
                            + (i >> 1).clamp(0, w as i32 - 1) as usize]
                            as i32
                    };
                    let mut v = get(sx, sy);
                    let shift = (sx & 1) + (sy & 1);
                    if sx & 1 != 0 {
                        v += get(sx + 1, sy)
                    }
                    if sy & 1 != 0 {
                        v += get(sx, sy + 1);
                        if sx & 1 != 0 {
                            v += get(sx + 1, sy + 1)
                        }
                    }
                    sum += (v + shift) >> shift;
                    count += 1;
                }
                if count == 2 {
                    sum = (sum + 1) / 2
                }
                if let Some(ref r) = residual {
                    sum += r[y * 8 + x].round() as i32
                }
                self.current[base + (y0 + step * y) * w + x0 + x] = sum.clamp(0, 255) as u8;
            }
        }
        Some(())
    }
    fn slice(&mut self, b: &mut Bits, row: usize) -> Option<()> {
        let mut q = self.p.scale(b)?;
        while b.flag()? {
            b.skip(8)?
        }
        let mut cursor = row * (self.width / 16);
        let reset = [128i32 << self.p.precision; 3];
        let mut dc = reset;
        let mut mv = [[0; 2]; 2];
        let mut last = None;
        let kind = self.p.kind;
        while b.end > b.pos && b.clone().get(11.min(b.end - b.pos))? != 0 {
            let mut gap = 0;
            loop {
                match b.code(85)? {
                    34 => gap += 33,
                    35 => continue,
                    n => {
                        gap += n - 1;
                        break;
                    }
                }
            }
            if last.is_none() {
                cursor += gap
            } else if gap > 0 {
                dc = reset;
                if kind == 2 {
                    mv = [[0; 2]; 2]
                }
                let mode = if kind == 2 { 8 } else { last? & 12 };
                if mode == 0 {
                    return None;
                }
                for _ in 0..gap {
                    if std::mem::replace(self.filled.get_mut(cursor)?, true) {
                        return None;
                    }
                    for j in 0..6 {
                        self.reconstruct(cursor, mode, mv, false, j, None)?
                    }
                    cursor += 1;
                }
            }
            if std::mem::replace(self.filled.get_mut(cursor)?, true) {
                return None;
            }
            let mut mode = b.code(85 + kind)?;
            let intra = mode & 1 != 0;
            if !self.p.frame_motion && mode & 12 != 0 && b.get(2)? != 2 {
                return None;
            }
            let field = !self.p.frame_motion && mode & 3 != 0 && b.flag()?;
            if mode & 16 != 0 {
                q = self.p.scale(b)?
            }
            if intra && !self.p.conceal {
                mv = [[0; 2]; 2]
            } else {
                for d in 0..2 {
                    if mode & (8 >> d) != 0 || (intra && d == 0) {
                        self.p.mv(b, d, &mut mv[d])?
                    }
                }
                if intra {
                    b.skip(1)?
                }
            }
            if !intra {
                dc = reset;
                if kind == 2 && mode & 8 == 0 {
                    mv[0] = [0; 2];
                    mode |= 8
                }
            }
            let pattern = if mode & 2 != 0 {
                b.code(81)?
            } else if intra {
                63
            } else {
                0
            };
            for j in 0usize..6 {
                let c = j.saturating_sub(3);
                let residual = if pattern & (32 >> j) != 0 {
                    Some(self.block(b, intra, c, &mut dc[c], q)?)
                } else {
                    None
                };
                self.reconstruct(cursor, mode, mv, field, j, residual)?;
            }
            last = Some(mode);
            cursor += 1;
        }
        last.map(|_| ())
    }
    fn present(&self, m: &mut Media, v: &[u8]) -> Option<()> {
        if v.is_empty() || m.w == 0 || m.h == 0 {
            return None;
        }
        let mut data = Vec::new();
        let mut base = 0;
        for s in [1, 2, 2] {
            for y in 0..m.h.div_ceil(s) {
                let i = base + y * self.width / s;
                data.extend_from_slice(v.get(i..i + m.w.div_ceil(s))?)
            }
            base += self.width * self.height / (s * s);
        }
        m.yuv(&data, b"420")?;
        Some(())
    }
    fn finish(&mut self, m: &mut Media) -> Option<()> {
        if self.current.is_empty() {
            return Some(());
        }
        if self.filled.contains(&false) {
            return None;
        }
        let pixels = std::mem::take(&mut self.current);
        if self.p.kind == 3 {
            self.present(m, &pixels)?
        } else if self.direct {
            self.present(m, &pixels)?;
            self.refs.swap(0, 1);
            self.refs[1] = pixels
        } else {
            if !self.refs[1].is_empty() {
                self.present(m, &self.refs[1])?
            }
            self.refs.swap(0, 1);
            self.refs[1] = pixels;
        }
        Some(())
    }
    fn matrices(&mut self, b: &mut Bits) -> Option<()> {
        for mat in &mut self.matrix {
            if b.flag()? {
                for i in Z {
                    mat[i] = b.get(8)? as i32;
                    if mat[i] == 0 {
                        return None;
                    }
                }
            }
        }
        Some(())
    }
    fn unit(&mut self, m: &mut Media, id: u8, b: &mut Bits) -> Option<()> {
        if matches!(id, 0 | 179 | 183 | 184) {
            self.finish(m)?
        }
        match id {
            179 => {
                let w = b.get(12)?;
                let h = b.get(12)?;
                b.skip(4)?;
                let fps = *[
                    0.,
                    24000. / 1001.,
                    24.,
                    25.,
                    30000. / 1001.,
                    30.,
                    50.,
                    60000. / 1001.,
                    60.,
                ]
                .get(b.get(4)?)?;
                if self.width != 0 && (m.w != w || m.h != h) {
                    return None;
                }
                m.dimensions(w, h, fps)?;
                self.width = w.next_multiple_of(16);
                self.height = h.next_multiple_of(16);
                b.skip(30)?;
                self.matrix = [DEFAULT, [16; 64]];
                self.matrices(b)?;
                self.p = Params::default();
            }
            0 => {
                if self.width == 0 {
                    return None;
                }
                b.skip(10)?;
                let kind = b.get(3)?;
                if !(1..=3).contains(&kind) {
                    return None;
                }
                b.skip(16)?;
                self.p = Params {
                    kind,
                    second: self.p.second,
                    frame_motion: true,
                    ..Default::default()
                };
                for i in 0..kind - 1 {
                    self.p.full[i] = b.flag()?;
                    self.p.codes[i] = [b.get(3)?; 2]
                }
                self.current = vec![0; self.width * self.height * 3 / 2];
                self.filled = vec![false; self.width * self.height / 256];
            }
            181 => match b.get(4)? {
                1 => {
                    b.skip(9)?;
                    if b.get(2)? != 1 || b.get(4)? != 0 {
                        return None;
                    }
                    b.skip(20)?;
                    m.fps *= (b.get(2)? + 1) as f64 / (b.get(5)? + 1) as f64;
                    self.p.second = true;
                }
                3 => {
                    self.matrices(b)?;
                    if b.get(2)? != 0 {
                        return None;
                    }
                }
                8 => {
                    let p = &mut self.p;
                    for a in p.codes.iter_mut().flatten() {
                        *a = b.get(4)?
                    }
                    p.precision = b.get(2)?;
                    if b.get(2)? != 3 {
                        return None;
                    }
                    b.skip(1)?;
                    p.frame_motion = b.flag()?;
                    p.conceal = b.flag()?;
                    p.nonlinear = b.flag()?;
                    p.table = b.flag()?;
                    p.alternate = b.flag()?;
                }
                2 => {
                    b.skip(3)?;
                    if b.flag()? {
                        m.signal.primaries = b.get(8)?;
                        m.signal.transfer = b.get(8)?;
                        m.signal.matrix = b.get(8)?
                    }
                }
                7 => (),
                _ => return None,
            },
            1..=175 => {
                if self.current.is_empty() {
                    return None;
                }
                let row = id as usize - 1 + if m.h > 2800 { b.get(3)? * 128 } else { 0 };
                self.slice(b, row)?;
            }
            178 | 183 | 184 => (),
            _ => return None,
        }
        Some(())
    }
}
fn new_decoder() -> Decoder {
    Decoder {
        p: Params::default(),
        matrix: [DEFAULT, [16; 64]],
        basis: basis(),
        width: 0,
        height: 0,
        refs: Default::default(),
        current: vec![],
        filled: vec![],
        direct: false,
    }
}
fn feed(d: &mut Decoder, m: &mut Media, mut data: &[u8]) -> Option<()> {
    while !data.is_empty() {
        let tail = data.strip_prefix(&[0, 0, 1])?;
        let (&id, tail) = tail.split_first()?;
        let n = tail
            .windows(3)
            .position(|v| v == [0, 0, 1])
            .unwrap_or(tail.len());
        d.unit(m, id, &mut Bits::new(&tail[..n]))?;
        data = &tail[n..];
    }
    d.finish(m)
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut d = new_decoder();
    feed(&mut d, m, data)?;
    d.present(m, &d.refs[1])
}

// Sequence headers are the reset points. An open GOP may start with
// backward-displayed pictures that still need the preceding sequence.
use std::io::{Read, Seek, SeekFrom};
pub(super) struct Indexed {
    decoder: Decoder,
    positions: Vec<u64>,
    anchors: Vec<(usize, usize)>,
    next: usize,
    display: usize,
}
impl Indexed {
    pub(super) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut window = u64::MAX;
        let mut offset = 0;
        let mut buf = vec![0u8; 256 * 1024];
        let mut positions = Vec::new();
        let mut anchors = Vec::new();
        let mut header = None;
        let mut key = None;
        let mut display = 0;
        let mut reference = false;
        loop {
            crate::index::active()?;
            let len = reader.read(&mut buf).ok()?;
            if len == 0 {
                break;
            }
            for &byte in &buf[..len] {
                window = window << 8 | byte as u64;
                offset += 1;
                match (window >> 16) as u32 {
                    0x1b3 => {
                        header = Some(offset - 6);
                    }
                    0x100 => {
                        if positions.len() >= 16_000_000 {
                            return None;
                        }
                        let kind = (window >> 3) & 7;
                        let index = positions.len();
                        let start = header.take();
                        positions.push(start.unwrap_or(offset - 6));
                        match kind {
                            1 | 2 => {
                                if reference {
                                    if let Some(i) = key.take() {
                                        anchors.push((display, i))
                                    }
                                    display += 1;
                                }
                                if kind == 1 && start.is_some() {
                                    key = Some(index)
                                }
                                reference = true;
                            }
                            3 => display += 1,
                            _ => return None,
                        }
                    }
                    _ => (),
                }
            }
        }
        if let Some(i) = key {
            anchors.push((display, i))
        }
        if anchors.first() != Some(&(0, 0)) {
            return None;
        }
        positions.push(offset);
        Some(Self {
            decoder: new_decoder(),
            positions,
            anchors,
            next: 0,
            display: 0,
        })
    }
    pub(super) fn count(&self) -> usize {
        self.positions.len() - 1
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        if n >= self.count() {
            return None;
        }
        let i = self.anchors.partition_point(|&(rank, _)| rank <= n) - 1;
        let (rank, key) = self.anchors[i];
        if n < self.display || self.next < key {
            self.decoder = new_decoder();
            self.next = key;
            self.display = rank;
        }
        loop {
            crate::index::active()?;
            m.frames.clear();
            if self.next == self.count() {
                self.decoder.present(m, &self.decoder.refs[1])?;
                self.next += 1;
            } else {
                let pos = *self.positions.get(self.next)?;
                let len = self.positions[self.next + 1].checked_sub(pos)?;
                if len > 64 << 20 {
                    return None;
                }
                reader.seek(SeekFrom::Start(pos)).ok()?;
                let mut data = vec![0; len as usize];
                reader.read_exact(&mut data).ok()?;
                self.next += 1;
                if self.decoder.refs[0].is_empty()
                    && data.starts_with(&[0, 0, 1, 0])
                    && (*data.get(5)? >> 3) & 7 == 3
                {
                    continue;
                }
                feed(&mut self.decoder, m, &data)?;
            }
            if m.frames.is_empty() {
                continue;
            }
            self.display += 1;
            if self.display == n + 1 {
                return Some(());
            }
        }
    }
}
impl Decoder {
    pub(super) fn new() -> Self {
        new_decoder()
    }
    pub(super) fn reset(&mut self) {
        self.refs = Default::default();
        self.current.clear();
    }
    /// Decode the unit of one picture and queue it in decoding order.
    pub(super) fn picture(&mut self, m: &mut Media, mut data: &[u8]) -> Option<()> {
        let start = data.windows(3).position(|w| w == [0, 0, 1])?;
        data = &data[start..];
        self.direct = true;
        let end = data.iter().rposition(|&b| b != 0)? + 1;
        feed(self, m, &data[..end])
    }
}
