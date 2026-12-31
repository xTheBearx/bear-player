// ISO/IEC 11172-2 and 13818-2 (H.262) up to the 4:2:2 and High profiles
// without scalability. Books 79..88 encode Annex B tables B.14, B.15, B.9,
// B.10 (absolute), B.12, B.13, B.1 and B.2..4.
use crate::{
    Media, Timeline,
    bits::{Bits, Lookup},
    codec::Shot,
    color::Chroma,
    idct,
    jpeg::Z,
    pool::{Crew, Finish, Progress, Rows, Shelf, Ticket, Writer},
};
use std::{
    ops::Range,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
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
static LOOKUP: LazyLock<Vec<Lookup>> = LazyLock::new(|| (79..89).map(Lookup::book).collect());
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
struct Picture {
    planes: [Arc<Rows<u8>>; 3],
    strides: [usize; 3],
    /// Finished lines of luma samples, also in the other planes.
    lines: Arc<Progress>,
}
/// Samples to predict from.
struct Source<'a> {
    planes: [&'a [u8]; 3],
    strides: [usize; 3],
    /// Lines of each plane, of which some may not be there yet.
    heights: [usize; 3],
}
struct Current {
    planes: [Writer<u8>; 3],
    strides: [usize; 3],
    reference: bool,
    /// Decoded fields.
    fields: usize,
    /// Macroblocks of the field or frame being decoded.
    filled: Vec<bool>,
    /// The first ones, which other threads can read already.
    open: usize,
    /// This must come last, so that it ends when all is written.
    lines: Finish,
}
/// What the headers say about a picture, and its references.
struct Coded<'a> {
    p: &'a Params,
    s: &'a Sequence,
    matrix: &'a [[i32; 64]; 4],
    refs: [Option<&'a Picture>; 2],
}
/// The slices of a field or frame for a job.
struct Part {
    p: Params,
    s: Sequence,
    matrix: Box<[[i32; 64]; 4]>,
    /// Rows of macroblocks and places in the packet.
    slices: Vec<(usize, Range<usize>)>,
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
    shelves: Arc<[Shelf<u8>; 2]>,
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
        for (j, row) in copy
            .as_chunks_mut::<17>()
            .0
            .iter_mut()
            .take(bh + hy)
            .enumerate()
        {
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
impl Sequence {
    /// Row of a slice, which tall pictures code in two parts.
    fn row(&self, id: u8, b: &mut Bits) -> usize {
        let more = if self.h > 2800 {
            b.get(3).unwrap_or(0) * 128
        } else {
            0
        };
        id as usize - 1 + more
    }
    /// Sizes and line lengths of the planes.
    fn sizes(&self) -> ([usize; 3], [usize; 3]) {
        let (w, h) = (16 * self.columns, 16 * self.rows);
        let (sx, sy) = self.shifts();
        let chroma = (w >> sx) * (h >> sy);
        ([w * h, chroma, chroma], [w, w >> sx, w >> sx])
    }
    fn planes(&self, shelves: &[Shelf<u8>; 2]) -> [Writer<u8>; 3] {
        let mut i = 0;
        self.sizes().0.map(|n| {
            let mut plane = shelves[usize::from(i > 0)].writer(n, 128);
            plane.from(0).fill(128);
            i += 1;
            plane
        })
    }
}
impl Picture {
    fn planes(&self) -> [&[u8]; 3] {
        self.planes.each_ref().map(|p| p.ready())
    }
    /// The picture once some lines of it are finished.
    fn source(&self, lines: usize) -> Source<'_> {
        let heights = std::array::from_fn(|i| self.planes[i].len() / self.strides[i].max(1));
        self.lines.wait(lines.clamp(1, heights[0].max(1)));
        Source {
            planes: self.planes(),
            strides: self.strides,
            heights,
        }
    }
}
impl Current {
    fn source(&self) -> Source<'_> {
        let planes = self.planes.each_ref().map(|p| p.all());
        Source {
            planes,
            strides: self.strides,
            heights: std::array::from_fn(|i| planes[i].len() / self.strides[i].max(1)),
        }
    }
    fn share(&self) -> Picture {
        Picture {
            planes: self.planes.each_ref().map(|p| p.rows().clone()),
            strides: self.strides,
            lines: self.lines.0.clone(),
        }
    }
    /// Let other threads read all rows before the first gap.
    fn publish(&mut self, s: &Sequence) {
        let more = self.filled[self.open..].iter().take_while(|v| **v).count();
        let rows = (self.open + more) / s.columns;
        self.open = rows * s.columns;
        let (_, sy) = s.shifts();
        for (i, p) in self.planes.iter_mut().enumerate() {
            let lines = if i == 0 { 16 * rows } else { (16 * rows) >> sy };
            p.open(lines * self.strides[i])
        }
        self.lines.0.set(16 * rows)
    }
}
impl Coded<'_> {
    /// Predict lines from a frame or from one field of it.
    fn predict(
        &self,
        source: From<'_>,
        field: Option<usize>,
        (x, y): (usize, usize),
        v: Vector,
        lines: Lines,
        out: &mut Block,
        average: bool,
    ) {
        let s = self.s;
        let source = match source {
            From::Now(c) => c.source(),
            From::Old(p) => {
                // The last line, with a reserve for blocks and rounding.
                let last = (y as i64 + v[1] as i64 / 2 + 24).max(0) as usize;
                p.source(if field.is_some() { 2 * last } else { last })
            }
        };
        for (i, plane) in source.planes.iter().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let (width, height) = (source.strides[i], source.heights[i]);
            let (plane, stride, height) = match field {
                None => (*plane, width, height),
                Some(f) => (&plane[f * width..], 2 * width, height / 2),
            };
            let first = if lines.step == 2 {
                lines.first
            } else {
                lines.first >> sy
            };
            fetch(
                plane,
                stride,
                (width, height),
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
/// Where a prediction comes from.
#[derive(Clone, Copy)]
enum From<'a> {
    Old(&'a Picture),
    /// The first field of the same frame.
    Now(&'a Current),
}
mod slice;

impl Decoder {
    fn coded(&self) -> Option<Coded<'_>> {
        Some(Coded {
            p: &self.p,
            s: self.sequence.as_ref()?,
            matrix: self.matrix.as_ref()?,
            refs: self.refs.each_ref().map(|r| r.as_deref()),
        })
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
    // `bytes` is how much there is for it.
    fn begin(&mut self, bytes: usize) -> Option<Current> {
        self.refit()?;
        let s = self.sequence.as_ref()?;
        let p = &self.p;
        let field = p.structure != FRAME;
        let rows = if field { s.rows / 2 } else { s.rows };
        // An intra macroblock takes some 30 bits at least. A damaged header can
        // claim a size that takes a second to fill with nothing.
        if p.kind == 1 && bytes * 8 < s.columns * rows * 2 {
            return None;
        }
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
            planes: s.planes(&self.shelves),
            strides: s.sizes().1,
            reference: p.kind != 3,
            fields: 0,
            filled,
            open: 0,
            lines: Finish(Default::default()),
        })
    }
    // Finish a field or frame. The first field alone is shown twice.
    fn finish(&mut self, mut c: Current) {
        self.sized = true;
        let Some(coded) = self.coded() else {
            return;
        };
        let count = coded.conceal(&mut c);
        let mut double = (c.fields | self.p.structure != FRAME).then(|| {
            let planes = coded.s.planes(&self.shelves);
            Current {
                planes,
                strides: c.strides,
                reference: false,
                fields: 0,
                filled: vec![],
                open: 0,
                lines: Finish(Default::default()),
            }
        });
        self.concealed += count;
        c.fields |= self.p.structure;
        if let Some(double) = &mut double {
            let own = c.fields - TOP;
            for (i, plane) in double.planes.iter_mut().enumerate() {
                let stride = c.strides[i];
                let lines = plane.from(0).chunks_exact_mut(2 * stride);
                for (to, from) in lines.zip(c.planes[i].all().chunks_exact(2 * stride)) {
                    let from = &from[own * stride..][..stride];
                    to[..stride].copy_from_slice(from);
                    to[stride..].copy_from_slice(from)
                }
            }
            self.last = Some(Arc::new(double.share()));
            self.current = Some(c);
            return;
        }
        self.complete(&c)
    }
    /// Take the picture of a complete frame.
    fn complete(&mut self, c: &Current) {
        let done = Arc::new(c.share());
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
                    let structure = b.get(2)?;
                    if structure == 0 {
                        return None;
                    }
                    p.structure = structure;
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
        // Nothing is larger than 8K, apart from damaged headers, which would
        // take a gigabyte of memory.
        if s.w * s.h > 1 << 25 {
            return None;
        }
        if m.w == 0 || !self.sized {
            m.dimensions(s.w, s.h, s.fps)?
        }
        Some(())
    }
    /// Drop references of another size. A sequence header alone does not tell
    /// the colour layout yet, so only a picture can decide.
    fn refit(&mut self) -> Option<()> {
        let s = self.sequence.as_ref()?;
        let chroma = [s.shifts().0, s.shifts().1];
        let stride = 16 * s.columns;
        let size = [stride, 16 * s.rows];
        let fits = |strides: [usize; 3], [y, u, _]: [usize; 3]| {
            strides[0] == stride
                && y == size[0] * size[1]
                && strides[1] == stride >> chroma[0]
                && u == (size[0] >> chroma[0]) * (size[1] >> chroma[1])
        };
        let mut refs = self.refs.iter().flatten();
        if refs.any(|r| !fits(r.strides, r.planes.each_ref().map(|p| p.len()))) {
            self.refs = Default::default();
            self.current = None
        }
        let sizes = |c: &Current| c.planes.each_ref().map(|p| p.rows().len());
        if self
            .current
            .as_ref()
            .is_some_and(|c| !fits(c.strides, sizes(c)))
        {
            self.current = None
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
            // The next start code can begin with this one's last byte.
            let mut b = Bits::new(data.get(pos + 4..end).unwrap_or_default());
            match id {
                1..=175 => {
                    if current.is_none() {
                        current = Some(self.begin(data.len())?)
                    }
                    let c = current.as_mut()?;
                    let coded = self.coded()?;
                    let row = coded.s.row(id, &mut b);
                    if row * coded.s.columns < c.filled.len() {
                        // The rest of a damaged slice is concealed.
                        let _ = coded.slice(c, &mut b, row);
                    }
                }
                _ => {
                    // Other headers may change the size or the structure of
                    // the picture, which its remaining slices would not fit.
                    if !matches!(id, 178 | 183)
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
        p.lines.wait(usize::MAX);
        for (i, plane) in p.planes().iter().enumerate() {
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
    /// The state between two packets, to go back to. None between two fields.
    pub(super) fn save(&self) -> Option<Self> {
        self.current.is_none().then(|| Self {
            sequence: self.sequence.clone(),
            p: self.p.clone(),
            matrix: self.matrix.clone(),
            refs: self.refs.clone(),
            current: None,
            last: self.last.clone(),
            shelves: self.shelves.clone(),
            closed: self.closed,
            sized: self.sized,
            concealed: self.concealed,
        })
    }
    /// Start a job that decodes one frame or both of its fields. None if the
    /// unit needs `picture`, which the caller must then apply to the state
    /// before.
    pub(super) fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let mut refs = Default::default();
        let mut parts: Vec<Part> = vec![];
        let mut frame: Option<Current> = None;
        // Whether slices may follow.
        let mut open = false;
        let mut pos = start_code(data, 0)?;
        while pos < data.len() {
            let end = start_code(data, pos + 3).unwrap_or(data.len());
            let id = *data.get(pos + 3)?;
            let mut b = Bits::new(data.get(pos + 4..end).unwrap_or_default());
            if let 1..=175 = id {
                if !open {
                    // The second field continues the frame of the first one.
                    self.current = frame.take();
                    let more = self.current.is_some();
                    let c = self.begin(data.len())?;
                    refs = self.refs.clone();
                    if more != (c.fields != 0) {
                        return None;
                    }
                    frame = Some(c);
                    parts.push(Part {
                        p: self.p.clone(),
                        s: self.sequence.clone()?,
                        matrix: self.matrix.clone()?,
                        slices: vec![],
                    });
                    open = true
                }
                let row = self.sequence.as_ref()?.row(id, &mut b);
                parts.last_mut()?.slices.push((row, pos + 4..end))
            } else {
                if open && !matches!(id, 0 | 178 | 183) {
                    return None;
                }
                if id == 0
                    && let Some(c) = &mut frame
                {
                    c.fields |= parts.last()?.p.structure;
                    if c.fields == FRAME {
                        return None;
                    }
                    self.sized = true;
                    open = false
                }
                self.header(m, id, &mut b)?
            }
            pos = end
        }
        let c = frame?;
        let s = self.sequence.clone()?;
        if c.fields | parts.last()?.p.structure != FRAME || (m.w, m.h) != (s.w, s.h) {
            return None;
        }
        self.sized = true;
        self.complete(&c);
        let picture = self.last.clone()?;
        let (data, mut m) = (data.to_vec(), m.apart());
        Some(crew.run(move |stop| {
            Part::run(&parts, &data, c, &refs, stop)?;
            let mut shot = Shot::default();
            shot.show(wanted, move || {
                m.picture(&Self::visible(&s, &picture), 8, s.layout(), m.signal)?;
                Some(m)
            })?;
            Some(shot)
        }))
    }
    /// Forget all pictures but not the sequence parameters.
    pub(super) fn reset(&mut self) {
        self.refs = Default::default();
        self.current = None;
        self.last = None;
        self.closed = false;
    }
}
impl Part {
    /// Decode all fields of a frame. None if anything is damaged.
    fn run(
        parts: &[Self],
        data: &[u8],
        mut c: Current,
        refs: &[Option<Arc<Picture>>; 2],
        stop: &AtomicBool,
    ) -> Option<()> {
        c.fields = 0;
        for part in parts {
            let coded = Coded {
                p: &part.p,
                s: &part.s,
                matrix: &part.matrix,
                refs: refs.each_ref().map(|r| r.as_deref()),
            };
            let rows = part.s.rows / if part.p.structure == FRAME { 1 } else { 2 };
            c.filled.clear();
            c.filled.resize(part.s.columns * rows, false);
            for (row, place) in &part.slices {
                if stop.load(Relaxed) {
                    return None;
                }
                let mut b = Bits::new(&data[place.clone()]);
                coded.s.row(1, &mut b);
                if row * coded.s.columns >= c.filled.len() {
                    return None;
                }
                coded.slice(&mut c, &mut b, *row)?;
                // The lines of the first field lie between those of the other.
                if part.p.structure == FRAME {
                    c.publish(coded.s)
                }
            }
            if c.filled.contains(&false) {
                return None;
            }
            c.fields |= part.p.structure
        }
        Some(())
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

mod indexed;
pub(super) use indexed::{Indexed, arrange};

#[cfg(test)]
mod tests;
