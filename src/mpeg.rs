// ISO/IEC 11172-2 and 13818-2 (H.262) up to the 4:2:2 and High profiles
// without scalability. Books 79..88 encode Annex B tables B.14, B.15, B.9,
// B.10 (absolute), B.12, B.13, B.1 and B.2..4.
use crate::{Media, Timeline, bits::Bits, color::Chroma, idct, jpeg::Z};
use std::sync::{Arc, LazyLock};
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
/// Codes of up to nine bits resolve with one lookup.
struct Lookup {
    book: usize,
    short: [(u16, u8); 512],
}
static LOOKUP: LazyLock<Vec<Lookup>> = LazyLock::new(|| {
    (79..89)
        .map(|book| Lookup {
            book,
            short: std::array::from_fn(|i| {
                let word = ((i as u16) << 7).to_be_bytes();
                let mut b = Bits::new(&word);
                b.end = 9;
                b.code(book).map_or((0, 0), |v| (v as u16, b.pos as u8))
            }),
        })
        .collect()
});
fn peek(b: &Bits, n: usize) -> usize {
    let mut v = 0;
    for i in 0..4 {
        v = v << 8 | b.data.get(b.pos / 8 + i).copied().unwrap_or(0) as usize
    }
    v >> (32 - n - b.pos % 8) & ((1 << n) - 1)
}
impl Lookup {
    #[inline]
    fn read(&self, b: &mut Bits) -> Option<usize> {
        let (value, len) = self.short[peek(b, 9)];
        if len == 0 {
            return b.code(self.book);
        }
        b.skip(len as usize)?;
        Some(value as usize)
    }
}
#[derive(Clone, Default)]
struct Sequence {
    w: usize,
    h: usize,
    fps: f64,
    /// Macroblocks.
    columns: usize,
    rows: usize,
    second: bool,
    chroma: usize,
}
impl Sequence {
    fn layout(&self) -> Chroma {
        [Chroma::C420, Chroma::C422, Chroma::C444][self.chroma - 1]
    }
    /// Chroma subsampling shifts.
    fn shifts(&self) -> (usize, usize) {
        [(1, 1), (1, 0), (0, 0)][self.chroma - 1]
    }
}
const TOP: usize = 1;
const FRAME: usize = 3;
#[derive(Clone)]
struct Params {
    kind: usize,
    precision: usize,
    nonlinear: bool,
    alternate: bool,
    table: bool,
    full: [bool; 2],
    codes: [[usize; 2]; 2],
    /// Only frame prediction and frame DCT.
    simple: bool,
    conceal: bool,
    /// 1 for a top field, 2 for a bottom field and 3 for a frame.
    structure: usize,
    top_first: bool,
}
impl Default for Params {
    fn default() -> Self {
        Self {
            kind: 0,
            precision: 0,
            nonlinear: false,
            alternate: false,
            table: false,
            full: [false; 2],
            codes: [[0; 2]; 2],
            simple: true,
            conceal: false,
            structure: FRAME,
            top_first: true,
        }
    }
}
#[derive(Clone, Default)]
struct Picture {
    planes: [Vec<u8>; 3],
    strides: [usize; 3],
}
struct Current {
    picture: Picture,
    reference: bool,
    /// Decoded fields.
    fields: usize,
    /// Macroblocks of the field or frame being decoded.
    filled: Vec<bool>,
}
/// Predictions of one macroblock, every plane with 16 samples per line.
type Block = [[u8; 256]; 3];
type Vector = [i32; 2];
#[derive(Clone, Copy)]
struct Motion {
    vectors: [[Vector; 2]; 2],
    select: [[usize; 2]; 2],
}
#[derive(Default)]
pub(super) struct Decoder {
    sequence: Option<Sequence>,
    p: Params,
    /// Intra and other blocks of luma, then of chroma.
    matrix: Option<Box<[[i32; 64]; 4]>>,
    refs: [Option<Arc<Picture>>; 2],
    current: Option<Current>,
    last: Option<Arc<Picture>>,
    closed: bool,
    /// The size of the pictures is final.
    sized: bool,
    /// Macroblocks which had to be concealed.
    pub(super) concealed: usize,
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
    fn component(&self, b: &mut Bits, d: usize, axis: usize, old: i32) -> Option<i32> {
        let f = self.codes[d][axis];
        if !(1..=9).contains(&f) {
            return None;
        }
        let c = LOOKUP[3].read(b)? as i32;
        if c == 0 {
            return Some(old);
        }
        let negative = b.flag()?;
        let a = ((c - 1) << (f - 1)) + b.get(f - 1)? as i32 + 1;
        let limit = 16 << (f - 1);
        Some((old + if negative { -a } else { a } + limit).rem_euclid(2 * limit) - limit)
    }
}
// Average of up to four samples around a half sample position.
fn fetch(
    source: &[u8],
    stride: usize,
    (w, h): (usize, usize),
    (x, y): (i32, i32),
    (bw, bh): (usize, usize),
    out: &mut [u8],
    step: usize,
    average: bool,
) {
    let (hx, hy) = ((x & 1) as usize, (y & 1) as usize);
    let (x, y) = (x >> 1, y >> 1);
    let mut copy = [0; 17 * 17];
    let inside = x >= 0 && y >= 0 && x as usize + bw + hx <= w && y as usize + bh + hy <= h;
    let (source, stride) = if inside {
        (&source[y as usize * stride + x as usize..], stride)
    } else {
        // Damaged vectors may point anywhere.
        for (j, row) in copy.chunks_exact_mut(17).enumerate() {
            let line = (y.saturating_add(j as i32)).clamp(0, h as i32 - 1) as usize * stride;
            for (i, v) in row.iter_mut().enumerate() {
                *v = source[line + (x.saturating_add(i as i32)).clamp(0, w as i32 - 1) as usize]
            }
        }
        (&copy[..], 17)
    };
    for j in 0..bh {
        let a = &source[j * stride..][..bw + hx];
        let b = &source[(j + hy) * stride..][..bw + hx];
        let out = &mut out[j * step..][..bw];
        let mut line = [0u8; 16];
        let line = &mut line[..bw];
        match (hx, hy) {
            (0, 0) => line.copy_from_slice(a),
            (1, 0) => {
                for ((v, &p), &q) in line.iter_mut().zip(a).zip(&a[1..]) {
                    *v = ((p as u16 + q as u16 + 1) >> 1) as u8
                }
            }
            (0, _) => {
                for ((v, &p), &q) in line.iter_mut().zip(a).zip(b) {
                    *v = ((p as u16 + q as u16 + 1) >> 1) as u8
                }
            }
            _ => {
                for (i, v) in line.iter_mut().enumerate() {
                    let sum = a[i] as u16 + a[i + 1] as u16 + b[i] as u16 + b[i + 1] as u16;
                    *v = ((sum + 2) >> 2) as u8
                }
            }
        }
        if average {
            for (o, &v) in out.iter_mut().zip(&*line) {
                *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
            }
        } else {
            out.copy_from_slice(line)
        }
    }
}
/// Part of a macroblock: its first line and the distance between lines.
#[derive(Clone, Copy)]
struct Lines {
    first: usize,
    step: usize,
    count: usize,
}
impl Picture {
    fn new(s: &Sequence) -> Self {
        let (w, h) = (16 * s.columns, 16 * s.rows);
        let (sx, sy) = s.shifts();
        let chroma = vec![128; (w >> sx) * (h >> sy)];
        Self {
            planes: [vec![128; w * h], chroma.clone(), chroma],
            strides: [w, w >> sx, w >> sx],
        }
    }
    /// Predict lines from a frame or from one field of it.
    fn predict(
        &self,
        s: &Sequence,
        field: Option<usize>,
        (x, y): (usize, usize),
        v: Vector,
        lines: Lines,
        out: &mut Block,
        average: bool,
    ) {
        for (i, plane) in self.planes.iter().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let stride = self.strides[i];
            let height = plane.len() / stride;
            let (source, stride, height) = match field {
                None => (&plane[..], stride, height),
                Some(f) => (&plane[f * stride..], 2 * stride, height / 2),
            };
            let first = if lines.step == 2 {
                lines.first
            } else {
                lines.first >> sy
            };
            fetch(
                source,
                stride,
                (self.strides[i], height),
                (
                    2 * (x >> sx) as i32 + v[0] / (1 << sx),
                    2 * (y >> sy) as i32 + v[1] / (1 << sy),
                ),
                (16 >> sx, lines.count >> sy),
                &mut out[i][16 * first..],
                16 * lines.step,
                average,
            )
        }
    }
}
/// State of one slice.
struct Slice {
    q: i32,
    dc: [i32; 3],
    /// Predictors by vector, direction and axis.
    mv: [[Vector; 2]; 2],
}
impl Decoder {
    fn block(
        &self,
        b: &mut Bits,
        intra: bool,
        component: usize,
        slice: &mut Slice,
        coef: &mut [i32; 64],
    ) -> Option<()> {
        *coef = [0; 64];
        let mut pos = 0;
        let p = &self.p;
        let s = self.sequence.as_ref()?;
        if intra {
            let n = LOOKUP[4 + usize::from(component != 0)].read(b)?;
            let dc = &mut slice.dc[component];
            if n != 0 {
                let raw = b.get(n)? as i32;
                *dc += if raw < (1 << (n - 1)) {
                    raw + 1 - (1 << n)
                } else {
                    raw
                };
            }
            coef[0] = (*dc << (3 - p.precision)).clamp(-2048, 2047);
            pos = 1;
        }
        let chroma = component > 0 && s.chroma > 1;
        let matrix = &self.matrix.as_ref()?[usize::from(!intra) + 2 * usize::from(chroma)];
        let scan = if p.alternate { &ALT } else { &Z };
        let book = &LOOKUP[usize::from(intra && p.table)];
        let mut parity = coef[0];
        loop {
            let code = if pos == 0 && peek(b, 1) != 0 {
                b.skip(1)?;
                1
            } else {
                book.read(b)?
            };
            if code == 0 {
                break;
            }
            let level = if code == 2048 {
                pos += b.get(6)?;
                if s.second {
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
            let i = *scan.get(pos)?;
            let quant = matrix[i] * slice.q;
            let mut v = (level * 2 + if intra { 0 } else { level.signum() }) * quant / 32;
            if !s.second && v & 1 == 0 {
                v -= v.signum()
            }
            v = v.clamp(-2048, 2047);
            coef[i] = v;
            parity ^= v;
            pos += 1;
        }
        if s.second && parity & 1 == 0 {
            coef[63] ^= 1
        }
        Some(())
    }
    // Motion of all predictions in one direction.
    fn motion(
        &self,
        s: &Sequence,
        current: &Current,
        place: (usize, usize),
        kind: usize,
        d: usize,
        m: &Motion,
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let p = &self.p;
        let old = self.refs[if p.kind == 3 { d } else { 1 }].as_deref();
        let (x, y) = (16 * place.0, 16 * place.1);
        let all = Lines {
            first: 0,
            step: 1,
            count: 16,
        };
        if p.structure == FRAME {
            let old = old?;
            if kind == 2 {
                old.predict(s, None, (x, y), m.vectors[0][d], all, out, average);
                return Some(());
            }
            for r in 0..2 {
                let lines = Lines {
                    first: r,
                    step: 2,
                    count: 8,
                };
                if kind == 1 {
                    let f = Some(m.select[r][d]);
                    old.predict(s, f, (x, y / 2), m.vectors[r][d], lines, out, average);
                    continue;
                }
                // Dual prime: the same field first, then the opposite one.
                let base = m.vectors[0][d];
                old.predict(s, Some(r), (x, y / 2), base, lines, out, false);
                let far = if p.top_first == (r == 0) { 1 } else { 3 };
                let v = other(base, m.vectors[1][d], far, r);
                old.predict(s, Some(1 - r), (x, y / 2), v, lines, out, true);
            }
            return Some(());
        }
        let own = p.structure - TOP;
        // The second field of a frame may refer to the first one.
        let source = |field: usize| {
            if p.kind != 3 && current.fields != 0 && field != own {
                Some(&current.picture)
            } else {
                old
            }
        };
        match kind {
            1 => {
                let f = m.select[0][d];
                source(f)?.predict(s, Some(f), (x, y), m.vectors[0][d], all, out, average);
            }
            2 => {
                for r in 0..2 {
                    let f = m.select[r][d];
                    let lines = Lines {
                        first: 8 * r,
                        step: 1,
                        count: 8,
                    };
                    let at = (x, y + 8 * r);
                    source(f)?.predict(s, Some(f), at, m.vectors[r][d], lines, out, average);
                }
            }
            _ => {
                let base = m.vectors[0][d];
                source(own)?.predict(s, Some(own), (x, y), base, all, out, false);
                let v = other(base, m.vectors[1][d], 1, own);
                source(1 - own)?.predict(s, Some(1 - own), (x, y), v, all, out, true);
            }
        }
        Some(())
    }
    // Copy a prediction, or gray where there is none, into the picture.
    fn put(&self, s: &Sequence, current: &mut Current, place: (usize, usize), block: &Block) {
        let field = self.p.structure != FRAME;
        for (i, plane) in current.picture.planes.iter_mut().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let stride = current.picture.strides[i];
            let (first, step) = if field {
                ((self.p.structure - TOP) * stride, 2 * stride)
            } else {
                (0, stride)
            };
            let at = first + (place.1 * 16 >> sy) * step + (place.0 * 16 >> sx);
            for (j, row) in block[i].chunks_exact(16).take(16 >> sy).enumerate() {
                plane[at + j * step..][..16 >> sx].copy_from_slice(&row[..16 >> sx])
            }
        }
    }
    fn slice(&self, s: &Sequence, current: &mut Current, b: &mut Bits, row: usize) -> Option<()> {
        let p = &self.p;
        let q = p.scale(b)?;
        while b.flag()? {
            b.skip(8)?
        }
        let reset = [128i32 << p.precision; 3];
        let mut slice = Slice {
            q,
            dc: reset,
            mv: [[[0; 2]; 2]; 2],
        };
        let field = p.structure != FRAME;
        let own = if field { p.structure - TOP } else { 0 };
        // Zero vectors refer to the same field or frame.
        let still = if field { 1 } else { 2 };
        // MPEG-1 slices may continue on the next row.
        let mut cursor = row * s.columns;
        let mut last = None;
        let mut out: Block = [[0; 256]; 3];
        let mut coef = [0; 64];
        while b.end > b.pos && b.clone().get(11.min(b.end - b.pos))? != 0 {
            let mut gap = 0;
            loop {
                match LOOKUP[6].read(b)? {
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
                slice.dc = reset;
                if p.kind == 2 {
                    slice.mv = Default::default()
                }
                let mode = if p.kind == 2 { 8 } else { last? & 12 };
                if mode == 0 || cursor + gap > current.filled.len() {
                    return None;
                }
                let m = Motion {
                    vectors: self.scaled(&slice.mv),
                    select: [[own; 2]; 2],
                };
                for _ in 0..gap {
                    let place = (cursor % s.columns, cursor / s.columns);
                    self.mix(s, current, place, mode, still, &m, &mut out)?;
                    self.put(s, current, place, &out);
                    current.filled[cursor] = true;
                    cursor += 1;
                }
            }
            if cursor >= current.filled.len() {
                return None;
            }
            let place = (cursor % s.columns, cursor / s.columns);
            let mut mode = LOOKUP[6 + p.kind].read(b)?;
            let intra = mode & 1 != 0;
            let mut kind = still;
            if mode & 12 != 0 && !(p.simple && !field) {
                kind = b.get(2)?;
                if kind == 0 {
                    return None;
                }
            }
            let interlaced = !field && !p.simple && mode & 3 != 0 && b.flag()?;
            if mode & 16 != 0 {
                slice.q = p.scale(b)?
            }
            let mut m = Motion {
                vectors: Default::default(),
                select: [[own; 2]; 2],
            };
            if intra && !p.conceal {
                slice.mv = Default::default()
            } else {
                for d in 0..2 {
                    if mode & (8 >> d) != 0 || intra && d == 0 {
                        self.vectors(b, d, kind, &mut slice.mv, &mut m)?
                    }
                }
                if intra {
                    b.skip(1)?
                }
            }
            if !intra {
                slice.dc = reset;
                if p.kind == 2 && mode & 8 == 0 {
                    slice.mv = Default::default();
                    kind = still;
                    mode |= 8
                }
                self.mix(s, current, place, mode, kind, &m, &mut out)?;
                self.put(s, current, place, &out);
            }
            let blocks = [6, 8, 12][s.chroma - 1];
            let pattern = if mode & 2 != 0 {
                // Zero is only useful when more chroma blocks follow.
                let v = if peek(b, 9) == 1 {
                    b.skip(9)?;
                    0
                } else {
                    LOOKUP[2].read(b)?
                };
                v << (blocks - 6) | b.get(blocks - 6)?
            } else if intra {
                (1 << blocks) - 1
            } else {
                0
            };
            for j in (0..blocks).filter(|j| pattern >> (blocks - 1 - j) & 1 != 0) {
                let component = if j < 4 { 0 } else { 1 + (j & 1) };
                self.block(b, intra, component, &mut slice, &mut coef)?;
                idct::inverse(&mut coef);
                let (sx, sy) = if j < 4 { (0, 0) } else { s.shifts() };
                // Position in units of blocks.
                let (bx, by) = if j < 4 {
                    (j & 1, j >> 1)
                } else {
                    (j >> 3, j >> 1 & 1)
                };
                let stride = current.picture.strides[component];
                let (mut first, mut step) = if field {
                    (own * stride, 2 * stride)
                } else {
                    (0, stride)
                };
                first += (place.1 * 16 >> sy) * step + (place.0 * 16 >> sx) + 8 * bx;
                if interlaced && sy == 0 {
                    first += by * step;
                    step *= 2
                } else {
                    first += 8 * by * step
                }
                let plane = &mut current.picture.planes[component][first..];
                for (j, c) in coef.chunks_exact(8).enumerate() {
                    for (v, &c) in plane[j * step..][..8].iter_mut().zip(c) {
                        *v = (c + if intra { 0 } else { *v as i32 }).clamp(0, 255) as u8
                    }
                }
            }
            current.filled[cursor] = true;
            last = Some(mode);
            cursor += 1;
        }
        last.map(|_| ())
    }
    // Half sample vectors of the predictors.
    fn scaled(&self, mv: &[[Vector; 2]; 2]) -> [[Vector; 2]; 2] {
        mv.map(|r| std::array::from_fn(|d| r[d].map(|v| if self.p.full[d] { v * 2 } else { v })))
    }
    fn vectors(
        &self,
        b: &mut Bits,
        d: usize,
        kind: usize,
        mv: &mut [[Vector; 2]; 2],
        m: &mut Motion,
    ) -> Option<()> {
        let p = &self.p;
        let field = p.structure != FRAME;
        // Vectors for fields, two of them, and dual prime.
        let two = kind == if field { 2 } else { 1 };
        let dual = kind == 3;
        // Vectors for the fields of a frame picture have half the height.
        let half = !field && kind != 2;
        for r in 0..if two { 2 } else { 1 } {
            if (two || field) && !dual {
                m.select[r][d] = b.get(1)?
            }
            let mut extra = [0; 2];
            for axis in 0..2 {
                let shift = usize::from(half && axis == 1);
                let v = p.component(b, d, axis, mv[r][d][axis] >> shift)?;
                mv[r][d][axis] = v << shift;
                m.vectors[r][d][axis] = if p.full[d] { v * 2 } else { v };
                if dual && b.flag()? {
                    extra[axis] = if b.flag()? { -1 } else { 1 }
                }
            }
            if !two {
                mv[1][d] = mv[0][d]
            }
            if dual {
                m.vectors[1][d] = extra
            }
        }
        Some(())
    }
    fn mix(
        &self,
        s: &Sequence,
        current: &Current,
        place: (usize, usize),
        mode: usize,
        kind: usize,
        m: &Motion,
        out: &mut Block,
    ) -> Option<()> {
        if mode & 8 != 0 {
            self.motion(s, current, place, kind, 0, m, out, false)?
        }
        if mode & 4 != 0 {
            self.motion(s, current, place, kind, 1, m, out, mode & 8 != 0)?
        }
        Some(())
    }
    // Replace missing macroblocks with the same place in a reference.
    fn conceal(&mut self, s: &Sequence, current: &mut Current) {
        let still = if self.p.structure == FRAME { 2 } else { 1 };
        let own = if self.p.structure == FRAME {
            0
        } else {
            self.p.structure - TOP
        };
        let m = Motion {
            vectors: Default::default(),
            select: [[own; 2]; 2],
        };
        for i in 0..current.filled.len() {
            if !current.filled[i] {
                let place = (i % s.columns, i / s.columns);
                let mut out: Block = [[128; 256]; 3];
                let d = usize::from(self.p.kind == 3 && self.refs[0].is_none());
                let _ = self.motion(s, current, place, still, d, &m, &mut out, false);
                self.put(s, current, place, &out);
                self.concealed += 1;
            }
        }
    }
    fn matrices(&mut self, b: &mut Bits, chroma: bool) -> Option<()> {
        let all = self.matrix.as_mut()?;
        for k in 0..if chroma { 4 } else { 2 } {
            if b.flag()? {
                for i in Z {
                    let v = b.get(8)?.max(1) as i32;
                    all[k][i] = v;
                    if k < 2 {
                        all[k + 2][i] = v
                    }
                }
            }
        }
        Some(())
    }
    // Allocate a frame, or continue one with its other field.
    fn begin(&mut self) -> Option<Current> {
        let s = self.sequence.as_ref()?;
        let p = &self.p;
        let field = p.structure != FRAME;
        let rows = if field { s.rows / 2 } else { s.rows };
        let filled = vec![false; s.columns * rows];
        if let Some(mut c) = self.current.take()
            && c.fields == FRAME - p.structure
            && c.reference == (p.kind != 3)
        {
            c.filled = filled;
            return Some(c);
        }
        match p.kind {
            1 => (),
            2 => {
                self.refs[1].as_ref()?;
            }
            _ => {
                self.refs[1].as_ref()?;
                if self.refs[0].is_none() {
                    // Leading pictures of a closed group only look ahead.
                    if !self.closed {
                        return None;
                    }
                    self.refs[0] = self.refs[1].clone()
                }
            }
        }
        Some(Current {
            picture: Picture::new(s),
            reference: p.kind != 3,
            fields: 0,
            filled,
        })
    }
    // Finish a field or frame. The first field alone is shown twice.
    fn finish(&mut self, mut c: Current) {
        self.sized = true;
        let Some(s) = self.sequence.clone() else {
            return;
        };
        self.conceal(&s, &mut c);
        c.fields |= self.p.structure;
        if c.fields != FRAME {
            let mut picture = c.picture.clone();
            let own = c.fields - TOP;
            for (plane, &stride) in picture.planes.iter_mut().zip(&picture.strides) {
                for pair in plane.chunks_exact_mut(2 * stride) {
                    let (a, b) = pair.split_at_mut(stride);
                    if own == 0 {
                        b.copy_from_slice(a)
                    } else {
                        a.copy_from_slice(b)
                    }
                }
            }
            self.last = Some(Arc::new(picture));
            self.current = Some(c);
            return;
        }
        let done = Arc::new(c.picture);
        if c.reference {
            self.refs.swap(0, 1);
            self.refs[1] = Some(done.clone());
        }
        self.last = Some(done);
    }
    fn header(&mut self, m: &mut Media, id: u8, b: &mut Bits) -> Option<()> {
        match id {
            179 => {
                let w = b.get(12)?;
                let h = b.get(12)?;
                b.skip(4)?;
                let fps = *[
                    25.,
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
                b.skip(30)?;
                let s = Sequence {
                    w,
                    h,
                    fps,
                    columns: w.div_ceil(16),
                    rows: h.div_ceil(16),
                    second: false,
                    chroma: 1,
                };
                self.matrix = Some(Box::new([DEFAULT, [16; 64], DEFAULT, [16; 64]]));
                self.matrices(b, false)?;
                self.sequence = Some(s);
                self.resize(m)?;
            }
            0 => {
                self.sequence.as_ref()?;
                b.skip(10)?;
                let kind = b.get(3)?;
                if !(1..=3).contains(&kind) {
                    return None;
                }
                b.skip(16)?;
                self.p = Params {
                    kind,
                    ..Default::default()
                };
                for i in 0..kind - 1 {
                    self.p.full[i] = b.flag()?;
                    self.p.codes[i] = [b.get(3)?; 2]
                }
            }
            181 => match b.get(4)? {
                1 => {
                    let s = self.sequence.as_mut()?;
                    b.skip(8)?;
                    let progressive = b.flag()?;
                    s.chroma = b.get(2)?;
                    if s.chroma == 0 {
                        s.chroma = 1;
                        return None;
                    }
                    s.w = s.w & 4095 | b.get(2)? << 12;
                    s.h = s.h & 4095 | b.get(2)? << 12;
                    b.skip(21)?;
                    let up = b.get(2)? + 1;
                    s.fps *= up as f64 / (b.get(5)? + 1) as f64;
                    s.second = true;
                    s.columns = s.w.div_ceil(16);
                    s.rows = if progressive {
                        s.h.div_ceil(16)
                    } else {
                        2 * s.h.div_ceil(32)
                    };
                    self.resize(m)?;
                }
                2 => {
                    b.skip(3)?;
                    if b.flag()? {
                        m.signal.primaries = b.get(8)?;
                        m.signal.transfer = b.get(8)?;
                        m.signal.matrix = b.get(8)?
                    }
                }
                3 => self.matrices(b, true)?,
                8 => {
                    let p = &mut self.p;
                    for a in p.codes.iter_mut().flatten() {
                        *a = b.get(4)?
                    }
                    p.full = [false; 2];
                    p.precision = b.get(2)?;
                    p.structure = b.get(2)?;
                    if p.structure == 0 {
                        return None;
                    }
                    p.top_first = b.flag()?;
                    p.simple = b.flag()?;
                    p.conceal = b.flag()?;
                    p.nonlinear = b.flag()?;
                    p.table = b.flag()?;
                    p.alternate = b.flag()?;
                }
                _ => (),
            },
            184 => {
                b.skip(25)?;
                self.closed = b.flag()?;
            }
            _ => (),
        }
        Some(())
    }
    // Later sequence headers must describe pictures of the same size.
    fn resize(&mut self, m: &mut Media) -> Option<()> {
        let s = self.sequence.as_ref()?;
        if m.w == 0 || !self.sized {
            m.dimensions(s.w, s.h, s.fps)?
        }
        let size = Picture::new(s).planes.map(|p| p.len());
        if self
            .refs
            .iter()
            .flatten()
            .any(|r| r.planes.each_ref().map(Vec::len) != size || r.strides[0] != 16 * s.columns)
        {
            self.refs = Default::default();
            self.current = None;
        }
        Some(())
    }
    /// Decode one access unit without showing it.
    fn unit(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let mut current = None;
        let mut shown = None;
        let mut pos = start_code(data, 0)?;
        loop {
            let end = start_code(data, pos + 3).unwrap_or(data.len());
            let id = *data.get(pos + 3)?;
            let mut b = Bits::new(&data[pos + 4..end]);
            match id {
                1..=175 => {
                    if current.is_none() {
                        current = Some(self.begin()?)
                    }
                    let c = current.as_mut()?;
                    let s = self.sequence.clone()?;
                    let row = id as usize - 1
                        + if s.h > 2800 {
                            b.get(3).unwrap_or(0) * 128
                        } else {
                            0
                        };
                    if row * s.columns < c.filled.len() {
                        // The rest of a damaged slice is concealed.
                        let _ = self.slice(&s, c, &mut b, row);
                    }
                }
                _ => {
                    if id == 0
                        && let Some(c) = current.take()
                    {
                        self.finish(c);
                        shown = Some(())
                    }
                    let known = self.header(m, id, &mut b);
                    if matches!(id, 0 | 179) {
                        known?
                    }
                }
            }
            pos = end;
            if pos >= data.len() {
                break;
            }
        }
        if let Some(c) = current {
            self.finish(c);
            shown = Some(())
        }
        shown
    }
    fn present(&self, m: &mut Media, p: &Picture) -> Option<()> {
        let s = self.sequence.as_ref()?;
        if (m.w, m.h) != (s.w, s.h) {
            return None;
        }
        m.picture(&Self::visible(s, p), 8, s.layout(), m.signal)
    }
    fn visible(s: &Sequence, p: &Picture) -> Vec<u8> {
        let mut data = Vec::with_capacity(s.w * s.h * 3);
        for (i, plane) in p.planes.iter().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let (w, h) = ((s.w + sx) >> sx, (s.h + sy) >> sy);
            for row in plane.chunks_exact(p.strides[i]).take(h) {
                data.extend_from_slice(&row[..w])
            }
        }
        data
    }
    /// Decode one frame or both of its fields, with any headers in front,
    /// and queue exactly this picture. Units arrive in decoding order. A
    /// single first field is shown line doubled until the second completes
    /// it. Pictures without their references give None and are skipped.
    #[allow(dead_code)]
    pub(super) fn picture(&mut self, m: &mut Media, unit: &[u8]) -> Option<()> {
        let before = self.concealed;
        self.unit(m, unit)?;
        m.recovered += u64::from(self.concealed > before);
        let last = self.last.clone()?;
        self.present(m, &last)
    }
    /// Forget all pictures but not the sequence parameters.
    pub(super) fn reset(&mut self) {
        self.refs = Default::default();
        self.current = None;
        self.last = None;
        self.closed = false;
    }
}
// Vector for the field of opposite parity in dual prime prediction.
fn other(v: Vector, delta: Vector, distance: i32, parity: usize) -> Vector {
    let scale = |v: i32| (v * distance + i32::from(v > 0)) >> 1;
    [
        scale(v[0]) + delta[0],
        scale(v[1]) + delta[1] + if parity == 0 { -1 } else { 1 },
    ]
}
fn start_code(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from + 2;
    while let Some(&v) = data.get(i) {
        match v {
            0 => i += 1,
            1 if data[i - 1] == 0 && data[i - 2] == 0 => {
                return (i + 1 < data.len()).then_some(i - 2);
            }
            _ => i += if v == 1 { 1 } else { 3 },
        }
    }
    None
}
/// Whether a file begins with an elementary stream.
pub(super) fn probe(h: &[u8]) -> bool {
    let zeros = h.iter().take_while(|v| **v == 0).count();
    zeros >= 2 && matches!(h.get(zeros..zeros + 2), Some([1, 179 | 184]))
}
/// What the headers of an access unit say.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Unit {
    /// 1 for I, 2 for P and 3 for B pictures.
    pub(super) kind: usize,
    pub(super) temporal_reference: usize,
    /// The first picture is a field.
    pub(super) field: bool,
    /// A sequence header precedes the picture.
    pub(super) sequence: bool,
}
#[allow(dead_code)]
pub(super) fn unit(data: &[u8]) -> Option<Unit> {
    let mut found: Option<Unit> = None;
    let mut sequence = false;
    let mut pos = start_code(data, 0)?;
    loop {
        let b = &data[pos + 4..];
        match (data[pos + 3], &mut found) {
            (179, _) => sequence = true,
            (0, None) => {
                found = Some(Unit {
                    kind: (*b.get(1)? >> 3 & 7) as usize,
                    temporal_reference: (b[0] as usize) << 2 | b[1] as usize >> 6,
                    field: false,
                    sequence,
                })
            }
            (181, Some(u)) if b.first()? >> 4 == 8 => {
                u.field = b.get(2)? & 3 != 3;
                return found;
            }
            (0..=175, Some(_)) => return found,
            _ => (),
        }
        match start_code(data, pos + 3) {
            Some(p) => pos = p,
            None => return found,
        }
    }
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = std::io::Cursor::new(data);
    let mut s = Indexed::scan(&mut r)?;
    let mut frames = vec![];
    for i in 0..s.count() {
        s.load(&mut r, m, i)?;
        frames.append(&mut m.frames);
        if frames.len() * m.w * m.h * 3 > crate::LIMIT {
            return None;
        }
    }
    m.frames = frames;
    Some(())
}

// Random access to an elementary stream. Pictures are numbered in display
// order. Any intra picture is an entry point: the sequence header in force
// is read again before it.
use std::io::{Read, Seek, SeekFrom};
struct Entry {
    pos: u64,
    len: usize,
    kind: usize,
    /// Sequence header in force, and the entry point to start from.
    header: usize,
    key: usize,
    fields: usize,
    /// Display time in fields.
    ticks: usize,
}
pub(super) struct Indexed {
    decoder: Decoder,
    entries: Vec<Entry>,
    headers: Vec<(u64, usize)>,
    /// Entries in display order.
    order: Vec<usize>,
    varied: bool,
    next: usize,
    /// Entries of the two references.
    held: [Option<(usize, Arc<Picture>)>; 2],
}
impl Indexed {
    pub(super) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut s = Self {
            decoder: Decoder::default(),
            entries: vec![],
            headers: vec![],
            order: vec![],
            varied: false,
            next: 0,
            held: [None, None],
        };
        let mut buf = vec![0u8; 256 * 1024];
        let mut window = u64::MAX;
        let mut offset = 0u64;
        // Start of the headers before the next picture, and whether they
        // include a sequence header.
        let mut lead: Option<u64> = None;
        let mut sequence = None;
        let mut progressive = true;
        let mut closed = vec![];
        let mut shut = false;
        let mut end = None;
        loop {
            crate::index::active()?;
            let n = reader.read(&mut buf).ok()?;
            // Codes at the very end still need to leave the window.
            let last = n == 0;
            let tail = [0xffu8; 8];
            for &byte in if last { &tail[..] } else { &buf[..n] } {
                window = window << 8 | byte as u64;
                offset += 1;
                if window >> 40 != 1 {
                    continue;
                }
                let start = offset - 8;
                let b = (window as u32).to_be_bytes();
                match (window >> 32) as u8 {
                    0xb3 => {
                        lead.get_or_insert(start);
                        sequence = Some(start);
                        progressive = true;
                    }
                    0xb8 => {
                        lead.get_or_insert(start);
                        shut = b[3] & 64 != 0
                    }
                    0xb7 => end = Some(start),
                    0 => {
                        let kind = (b[1] >> 3 & 7) as usize;
                        let at = lead.take().unwrap_or(start);
                        if let Some(p) = sequence.take() {
                            s.headers.push((p, (start - p) as usize))
                        }
                        if s.entries.len() >= 16_000_000 {
                            return None;
                        }
                        if s.headers.is_empty() || !(1..=3).contains(&kind) {
                            // Nothing can be decoded before the first header.
                            continue;
                        }
                        if let Some(e) = s.entries.last_mut()
                            && e.len == 0
                        {
                            e.len = (at - e.pos) as usize
                        }
                        s.entries.push(Entry {
                            pos: at,
                            len: 0,
                            kind,
                            header: s.headers.len() - 1,
                            key: 0,
                            fields: FRAME,
                            ticks: 2,
                        });
                        closed.push(shut);
                    }
                    0xb5 if b[0] >> 4 == 1 && sequence.is_some() => progressive = b[1] & 8 != 0,
                    0xb5 if b[0] >> 4 == 8 && !s.entries.is_empty() => {
                        let n = s.entries.len();
                        let structure = (b[2] & 3) as usize;
                        let e = s.entries.last_mut()?;
                        e.fields = structure;
                        if b[3] & 2 != 0 {
                            e.ticks = match (progressive, b[3] & 128 != 0) {
                                (true, true) => 6,
                                (true, false) => 4,
                                _ => 3,
                            }
                        }
                        // Two fields of opposite parity form one entry.
                        if n > 1
                            && structure != 0
                            && s.entries[n - 2].fields == FRAME - structure
                            && (s.entries[n - 2].kind == 3) == (s.entries[n - 1].kind == 3)
                        {
                            s.entries.pop();
                            closed.pop();
                            let e = s.entries.last_mut()?;
                            e.fields = FRAME;
                            e.len = 0;
                        }
                    }
                    _ => (),
                }
            }
            if last {
                break;
            }
        }
        let total = offset - 8;
        let e = s.entries.last_mut()?;
        e.len = (end.filter(|&p| p > e.pos).unwrap_or(total) - e.pos) as usize;
        // Streams without intra pictures refresh gradually.
        let first = s.entries.iter().position(|e| e.kind == 1)?;
        s.entries.drain(..first);
        closed.drain(..first);
        let (mut key, mut previous) = (0, 0);
        let mut waiting = None;
        // References in total and since the last entry point.
        let (mut references, mut recent) = (0, 0);
        for i in 0..s.entries.len() {
            let e = &mut s.entries[i];
            if e.kind == 3 {
                // Pictures shown before an entry point need the one before
                // it. Only closed groups can start with such pictures.
                e.key = if recent >= 2 || closed[i] {
                    key
                } else {
                    previous
                };
                if references >= 2 || closed[i] {
                    s.order.push(i)
                }
                continue;
            }
            if e.kind == 1 {
                previous = key;
                key = i;
                recent = 0
            }
            e.key = key;
            recent += 1;
            references += 1;
            s.order.extend(waiting.replace(i));
        }
        s.order.extend(waiting);
        s.varied = s.entries.iter().any(|e| e.ticks != 2);
        Some(s)
    }
    pub(super) fn count(&self) -> usize {
        self.order.len()
    }
    fn timeline(&self, fps: f64) -> Option<Timeline> {
        let mut t = 0;
        let mut starts = Vec::with_capacity(self.order.len());
        for &i in &self.order {
            starts.push(t as f64 / 2. / fps);
            t += self.entries[i].ticks
        }
        let tail = self.entries[*self.order.last()?].ticks as f64 / 2. / fps;
        Timeline::ordered(starts, tail).map(|t| t.0)
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let goal = *self.order.get(n)?;
        m.frames.clear();
        if let Some((_, p)) = self.held.iter().flatten().find(|h| h.0 == goal) {
            let p = p.clone();
            return self.decoder.present(m, &p);
        }
        let key = self.entries[goal].key;
        let mut read = |pos: u64, len: usize| {
            if len > 64 << 20 {
                return None;
            }
            let mut data = vec![0; len];
            reader.seek(SeekFrom::Start(pos)).ok()?;
            reader.read_exact(&mut data).ok()?;
            Some(data)
        };
        if goal < self.next || self.next < key {
            self.decoder.reset();
            self.held = [None, None];
            self.next = key;
        }
        loop {
            crate::index::active()?;
            let i = self.next;
            let e = &self.entries[i];
            self.next += 1;
            if e.kind == 3 && i != goal {
                continue;
            }
            let start = self.held.iter().all(Option::is_none);
            if start {
                let (pos, len) = self.headers[e.header];
                let data = read(pos, len)?;
                // Only headers: there is nothing to show yet.
                let _ = self.decoder.unit(m, &data);
            }
            let data = read(e.pos, e.len)?;
            let before = self.decoder.concealed;
            let ok = self.decoder.unit(m, &data).is_some();
            let damaged = !ok || self.decoder.concealed > before;
            if damaged {
                m.recovered += 1
            }
            let picture = if ok {
                self.decoder.last.clone()?
            } else if m.recovery {
                // Repeat the latest picture.
                self.held.iter().flatten().last()?.1.clone()
            } else {
                return None;
            };
            if e.kind != 3 {
                self.held.swap(0, 1);
                self.held[1] = Some((i, picture.clone()));
            }
            if i == goal {
                self.decoder.present(m, &picture)?;
                if self.varied && m.timeline.start(usize::MAX, m.fps).is_finite() {
                    m.timeline = self.timeline(m.fps)?
                }
                return Some(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Five interlaced 4:2:2 pictures with B pictures, alternate scan, the
    // non-linear quantiser and the second intra table.
    fn sample() -> Vec<u8> {
        let text = include_str!("../tests/fixtures/interlaced.m2v.b64");
        let (mut value, mut bits, mut out) = (0u32, 0, vec![]);
        for c in text.bytes().filter(|c| !matches!(c, b'\n' | b'=')) {
            let set = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            value = value << 6 | set.iter().position(|&v| v == c).unwrap() as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((value >> bits) as u8)
            }
        }
        out
    }
    fn units(data: &[u8]) -> Vec<&[u8]> {
        let mut cuts = vec![0];
        let mut at = 0;
        let mut lead = None;
        while let Some(p) = start_code(data, at) {
            match data[p + 3] {
                179 | 184 => {
                    lead.get_or_insert(p);
                }
                0 => cuts.push(lead.take().unwrap_or(p)),
                _ => (),
            }
            at = p + 3
        }
        cuts.push(data.len());
        cuts.dedup();
        cuts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
    }
    fn digest(d: &Decoder) -> u32 {
        let s = d.sequence.as_ref().unwrap();
        let data = Decoder::visible(s, d.last.as_ref().unwrap());
        (0..)
            .zip(&data)
            .fold(0u32, |a, (i, &v)| a.wrapping_add((i % 251 + 1) * v as u32))
    }
    #[test]
    fn interlaced_tools_and_single_units() {
        let data = sample();
        let units = units(&data);
        let kinds: Vec<_> = units.iter().map(|u| unit(u).unwrap()).collect();
        assert_eq!(
            kinds.iter().map(|u| u.kind).collect::<Vec<_>>(),
            [1, 2, 3, 3, 2]
        );
        assert!(kinds[0].sequence && !kinds[1].sequence && !kinds[0].field);
        // Digests of the reference decoder, in display order.
        let expected = [82216686, 82277244, 82197785, 82239399, 82108167];
        let mut d = Decoder::default();
        let mut m = Media::default();
        let mut shown = [0; 5];
        for (u, k) in units.iter().zip(&kinds) {
            d.picture(&mut m, u).unwrap();
            shown[k.temporal_reference] = digest(&d);
        }
        assert_eq!(shown, expected);
        assert_eq!((m.w, m.h, m.frames.len(), m.recovered), (48, 64, 5, 0));
        // A stream entered at a predicted picture waits for an intra one.
        d.reset();
        assert!(d.picture(&mut m, units[2]).is_none());
        d.picture(&mut m, units[0]).unwrap();
        // The same pictures in display order with random access.
        let mut whole = Media::default();
        decode(&mut whole, &data).unwrap();
        assert_eq!(whole.frames.len(), 5);
        let mut r = std::io::Cursor::new(&data);
        let mut s = Indexed::scan(&mut r).unwrap();
        let mut one = Media::default();
        for i in [4, 1, 3, 0, 2] {
            s.load(&mut r, &mut one, i).unwrap();
            assert_eq!(one.frames[0], whole.frames[i]);
        }
    }
    #[test]
    fn damage_is_concealed() {
        let data = sample();
        let mut seed = 7u32;
        for _ in 0..300 {
            let mut bad = data.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let at = seed as usize / 7 % bad.len();
                bad[at] = (seed >> 24) as u8
            }
            bad.truncate(bad.len() - (seed >> 8) as usize % 900);
            let mut d = Decoder::default();
            let mut m = Media::default();
            for u in units(&bad) {
                let _ = d.picture(&mut m, u);
                unit(u);
            }
            let _ = decode(&mut Media::default(), &bad);
        }
        // A missing slice leaves the rest of the picture.
        let at = start_code(&data, 0).unwrap();
        let slice = (at..data.len())
            .find(|&i| data[i..].starts_with(&[0, 0, 1, 2]))
            .unwrap();
        let end = start_code(&data, slice + 3).unwrap();
        let mut bad = data.clone();
        bad.drain(slice..end);
        let mut m = Media::default();
        Decoder::default().picture(&mut m, units(&bad)[0]).unwrap();
        assert_eq!((m.frames.len(), m.recovered), (1, 1));
    }
}
