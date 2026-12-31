// Theora 3.2 and VP3.1, after the Theora specification. Rows count upwards
// from the bottom of the picture, as they do there.
use crate::{
    Media,
    color::{Chroma, Signal},
    flac::Bits,
};
/// Reads zeros past the end, which encoders may leave out.
struct Reader<'a>(Bits<'a>);
impl Reader<'_> {
    #[inline(always)]
    fn get(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let v = self.0.peek() >> (64 - n);
        self.0.pos += n;
        v as usize
    }
    fn flag(&mut self) -> bool {
        self.get(1) == 1
    }
    fn signed(&mut self, v: i16) -> i16 {
        if self.flag() { -v } else { v }
    }
    /// Length of a run of ones up to a limit, with the zero after it.
    fn ones(&mut self, limit: usize) -> usize {
        let n = (self.0.peek().leading_ones() as usize).min(limit);
        self.0.pos += n + (n < limit) as usize;
        n
    }
}
/// A Huffman code as a tree. Leaves have the token below -1.
struct Tree {
    nodes: Vec<[i16; 2]>,
    /// Token and length of short codes, or a node and zero.
    quick: Vec<(i16, u8)>,
}
const QUICK: usize = 9;
impl Tree {
    /// `leaf` tells whether a code ends here and its token.
    fn new(mut leaf: impl FnMut() -> Option<i16>) -> Option<Self> {
        fn grow(
            nodes: &mut Vec<[i16; 2]>,
            leaf: &mut dyn FnMut() -> Option<i16>,
            depth: usize,
        ) -> Option<i16> {
            if depth > 32 || nodes.len() > 31 {
                return None;
            }
            if let Some(token) = leaf() {
                return Some(-1 - token);
            }
            let at = nodes.len();
            nodes.push([0; 2]);
            for i in 0..2 {
                nodes[at][i] = grow(nodes, leaf, depth + 1)?
            }
            Some(at as i16)
        }
        let mut nodes = vec![];
        let root = grow(&mut nodes, &mut leaf, 0)?;
        let quick = (0..1 << QUICK).map(|bits: usize| {
            let mut at = root;
            for n in 0..=QUICK {
                if at < 0 {
                    return (-1 - at, n as u8);
                }
                if n < QUICK {
                    at = nodes[at as usize][bits >> (QUICK - 1 - n) & 1]
                }
            }
            (at, 255)
        });
        let quick = quick.collect();
        Some(Self { nodes, quick })
    }
    #[inline(always)]
    fn next(&self, r: &mut Reader) -> i16 {
        let word = r.0.peek();
        let (v, n) = self.quick[(word >> (64 - QUICK)) as usize];
        if n < 255 {
            r.0.pos += n as usize;
            return v;
        }
        let (mut at, mut n) = (v, QUICK);
        while at >= 0 {
            at = self.nodes[at as usize][(word >> (63 - n)) as usize & 1];
            n += 1
        }
        r.0.pos += n;
        -1 - at
    }
}
/// The stream headers, or the fixed values of VP3.
struct Setup {
    old: bool,
    /// Size in macroblocks.
    cols: usize,
    rows: usize,
    /// Visible part: left, top, width and height.
    window: [usize; 4],
    chroma: Chroma,
    signal: Signal,
    limits: [u8; 64],
    /// Quantisers for intra and inter blocks of each plane by index.
    matrices: Vec<[u16; 64]>,
    trees: Vec<Tree>,
}
fn ilog(v: usize) -> usize {
    (usize::BITS - v.leading_zeros()) as usize
}
/// The three packets of a Theora header, joined as in Matroska.
pub(crate) fn headers(private: &[u8]) -> Option<[&[u8]; 3]> {
    // Other containers put a length of two bytes before each packet.
    if private.starts_with(&[0, 42]) {
        let mut rest = private;
        let mut next = || {
            let n = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]) as usize;
            let packet = rest.get(2..2 + n)?;
            rest = &rest[2 + n..];
            Some(packet)
        };
        return Some([next()?, next()?, next()?]);
    }
    if *private.first()? != 2 {
        return None;
    }
    let mut at = 1;
    let mut sizes = [0; 2];
    for n in &mut sizes {
        loop {
            let v = *private.get(at)?;
            at += 1;
            *n += v as usize;
            if v < 255 {
                break;
            }
        }
    }
    let first = private.get(at..at + sizes[0])?;
    let second = private.get(at + sizes[0]..at + sizes[0] + sizes[1])?;
    Some([first, second, private.get(at + sizes[0] + sizes[1]..)?])
}
pub(crate) struct Info {
    pub size: [usize; 2],
    pub fps: f64,
    /// Bits of a position that count the pictures since a complete one.
    pub shift: usize,
    /// Positions count from zero instead of one.
    pub early: bool,
}
pub(crate) fn info(first: &[u8]) -> Option<Info> {
    if !first.starts_with(b"\x80theora\x03\x02") || first.len() < 42 {
        return None;
    }
    let get = |at: usize, n: usize| {
        first[at..at + n]
            .iter()
            .fold(0, |v, &b| v << 8 | b as usize)
    };
    Some(Info {
        size: [get(14, 3), get(17, 3)],
        fps: get(22, 4) as f64 / get(26, 4).max(1) as f64,
        shift: get(40, 2) >> 5 & 31,
        early: first[9] == 0,
    })
}
/// Shape of the pixels in the first header.
pub(crate) fn shape(private: &[u8]) -> Option<f64> {
    let first = headers(private)?[0];
    let get = |at: usize| crate::demux::number(first.get(at..at + 3)?).try_into().ok();
    let (a, b): (u32, u32) = (get(30)?, get(33)?);
    (a > 0 && b > 0).then_some(a as f64 / b as f64)
}
impl Setup {
    fn new(private: &[u8]) -> Option<Self> {
        let [first, _, last] = headers(private)?;
        let info = info(first)?;
        let get = |at: usize, n: usize| {
            first[at..at + n]
                .iter()
                .fold(0, |v, &b| v << 8 | b as usize)
        };
        let (cols, rows) = (get(10, 2), get(12, 2));
        let [w, h] = info.size;
        let (x, y) = (get(20, 1), get(21, 1));
        if cols * rows == 0
            || cols * rows > 1 << 18
            || w == 0
            || h == 0
            || x + w > cols * 16
            || y + h > rows * 16
        {
            return None;
        }
        let chroma = match first[41] >> 3 & 3 {
            0 => Chroma::C420,
            2 => Chroma::C422,
            3 => Chroma::C444,
            _ => return None,
        };
        let (primaries, matrix) = match first[36] {
            1 => (4, 6),
            2 => (5, 6),
            _ => (0, 0),
        };
        if !last.starts_with(b"\x82theora") {
            return None;
        }
        let mut r = Reader(Bits::new(&last[7..]));
        let n = r.get(3);
        let limits = std::array::from_fn(|_| r.get(n) as u8);
        let mut scales = [[0; 64]; 2];
        for s in &mut scales {
            let n = r.get(4) + 1;
            s.fill_with(|| r.get(n))
        }
        let count = r.get(9) + 1;
        if count > 384 || (r.0.pos >> 3) + count * 64 > last.len() {
            return None;
        }
        let bases: Vec<[u8; 64]> = (0..count)
            .map(|_| std::array::from_fn(|_| r.get(8) as u8))
            .collect();
        // Sizes of the ranges and the matrices at their ends.
        let mut ranges: Vec<(Vec<usize>, Vec<usize>)> = vec![];
        for i in 0..6 {
            if i > 0 && !r.flag() {
                let back = if i >= 3 && r.flag() { 3 } else { 1 };
                ranges.push(ranges[i - back].clone());
                continue;
            }
            let mut sizes = vec![];
            let mut ends = vec![r.get(ilog(count - 1))];
            let mut at = 0;
            while at < 63 {
                let n = r.get(ilog(62 - at)) + 1;
                at += n;
                sizes.push(n);
                ends.push(r.get(ilog(count - 1)))
            }
            if at > 63 || ends.iter().any(|&e| e >= count) {
                return None;
            }
            ranges.push((sizes, ends))
        }
        let trees = (0..80).map(|_| Tree::new(|| r.flag().then(|| r.get(5) as i16)));
        Some(Self {
            old: false,
            cols,
            rows,
            window: [x, rows * 16 - y - h, w, h],
            chroma,
            signal: Signal {
                primaries,
                matrix,
                ..Default::default()
            },
            limits,
            trees: trees.collect::<Option<_>>()?,
            matrices: matrices(&scales, &bases, &ranges),
        })
    }
    /// VP3.1 has fixed tables and no header.
    fn vp3(w: usize, h: usize) -> Option<Self> {
        let (cols, rows) = (w.div_ceil(16), h.div_ceil(16));
        if cols * rows == 0 || cols * rows > 1 << 18 {
            return None;
        }
        let ranges: Vec<_> = [0, 1, 1, 2, 2, 2].map(|i| (vec![63], vec![i, i])).into();
        let trees = TOKENS.iter().map(|&(lengths, tokens)| {
            // Codes in ascending order are given by their lengths.
            let (mut i, mut depth, mut path) = (0, 0u8, 0u32);
            Tree::new(|| {
                if (lengths[i] - b'a') > depth {
                    depth += 1;
                    path <<= 1;
                    return None;
                }
                let v = tokens[i];
                i += 1;
                while path & 1 == 1 {
                    path >>= 1;
                    depth -= 1
                }
                path |= 1;
                Some(if v >= b'a' { v - b'a' + 10 } else { v - b'0' } as i16)
            })
        });
        Some(Self {
            old: true,
            cols,
            rows,
            window: [0, 0, w, h],
            chroma: Chroma::C420,
            signal: Signal::default(),
            limits: LIMITS,
            trees: trees.collect::<Option<_>>()?,
            matrices: matrices(&[AC, DC], &BASES, &ranges),
        })
    }
}
fn matrices(
    scales: &[[usize; 64]; 2],
    bases: &[[u8; 64]],
    ranges: &[(Vec<usize>, Vec<usize>)],
) -> Vec<[u16; 64]> {
    let mut out = vec![];
    for (i, (sizes, ends)) in ranges.iter().enumerate() {
        for q in 0..64 {
            let (mut start, mut k) = (0, 0);
            while q > start + sizes[k] {
                start += sizes[k];
                k += 1
            }
            let n = sizes[k];
            let (a, b) = (&bases[ends[k]], &bases[ends[k + 1]]);
            out.push(std::array::from_fn(|c| {
                let base = 2 * (start + n - q) * a[c] as usize + 2 * (q - start) * b[c] as usize;
                let base = (base + n) / (2 * n);
                let least = (8 << (c == 0) as usize) << (i > 2) as usize;
                let scale = scales[(c == 0) as usize][q];
                (scale * base / 100 * 4).min(4096).max(least) as u16
            }))
        }
    }
    out
}
/// Where the blocks lie, which depends on the size alone.
#[derive(Default)]
struct Map {
    /// Blocks per row and rows of each plane, and its first block.
    planes: [(usize, usize, usize); 3],
    /// Blocks in coded order, and where each superblock begins there.
    order: Vec<u32>,
    supers: Vec<u32>,
    /// The macroblocks in coded order: four luma blocks from the lower left,
    /// then the chroma blocks of both planes.
    squares: Vec<([u32; 4], [u32; 8])>,
    colour: usize,
}
impl Map {
    fn new(s: &Setup) -> Self {
        const CURVE: [(usize, usize); 16] = [
            (0, 0),
            (1, 0),
            (1, 1),
            (0, 1),
            (0, 2),
            (0, 3),
            (1, 3),
            (1, 2),
            (2, 2),
            (2, 3),
            (3, 3),
            (3, 2),
            (3, 1),
            (2, 1),
            (2, 0),
            (3, 0),
        ];
        let (fx, fy) = s.chroma.factors().unwrap_or((1, 1));
        let luma = (s.cols * 2, s.rows * 2);
        let small = (luma.0 / fx, luma.1 / fy);
        let mut m = Self::default();
        let mut first = 0;
        for (p, (w, h)) in [luma, small, small].into_iter().enumerate() {
            m.planes[p] = (w, h, first);
            for sy in (0..h).step_by(4) {
                for sx in (0..w).step_by(4) {
                    m.supers.push(m.order.len() as u32);
                    for (x, y) in CURVE.map(|(x, y)| (sx + x, sy + y)) {
                        if x < w && y < h {
                            m.order.push((first + y * w + x) as u32)
                        }
                    }
                }
            }
            first += w * h
        }
        m.supers.push(m.order.len() as u32);
        m.colour = 2 * (2 / fx) * (2 / fy);
        for sy in (0..s.rows).step_by(2) {
            for sx in (0..s.cols).step_by(2) {
                for (x, y) in [(0, 0), (0, 1), (1, 1), (1, 0)].map(|(x, y)| (sx + x, sy + y)) {
                    if x >= s.cols || y >= s.rows {
                        continue;
                    }
                    let at = |p: usize, x: usize, y: usize| {
                        let (w, _, first) = m.planes[p];
                        (first + y * w + x) as u32
                    };
                    let (x, y) = (2 * x, 2 * y);
                    let four = [
                        at(0, x, y),
                        at(0, x + 1, y),
                        at(0, x, y + 1),
                        at(0, x + 1, y + 1),
                    ];
                    let mut colour = [0; 8];
                    let mut n = 0;
                    for p in 1..3 {
                        for v in 0..2 / fy {
                            for u in 0..2 / fx {
                                colour[n] = at(p, x / fx + u, y / fy + v);
                                n += 1
                            }
                        }
                    }
                    m.squares.push((four, colour))
                }
            }
        }
        m
    }
}
type Planes = [Vec<u8>; 3];
#[derive(Default)]
pub(crate) struct Decoder {
    setup: Option<Setup>,
    map: Map,
    last: Option<std::sync::Arc<Planes>>,
    golden: Option<std::sync::Arc<Planes>>,
    coded: Vec<bool>,
    /// Coding mode, motion and quantiser of each block.
    modes: Vec<u8>,
    moves: Vec<[i8; 2]>,
    levels: Vec<u8>,
    counts: Vec<u8>,
    values: Vec<[i16; 64]>,
}
/// Whether a packet holds a picture that needs no other.
pub(crate) fn key(data: &[u8], old: bool) -> bool {
    data.first()
        .is_some_and(|b| b & if old { 128 } else { 192 } == 0)
}
/// Reference picture of a coding mode: none, the last or the golden one.
const REFERENCE: [u8; 8] = [1, 0, 1, 1, 1, 2, 2, 1];
const FOUR: u8 = 7;
/// Decode a string of flags stored as run lengths.
fn runs(
    r: &mut Reader,
    n: usize,
    long: bool,
    old: bool,
    mut put: impl FnMut(usize, bool),
) -> Option<()> {
    let mut done = 0;
    if n == 0 {
        return Some(());
    }
    let mut bit = r.flag();
    loop {
        let run = if long {
            let k = r.ones(6);
            [1, 2, 4, 6, 10, 18, 34][k] + r.get([0, 1, 1, 2, 3, 4, 12][k])
        } else {
            let k = r.ones(5);
            [1, 3, 5, 7, 11, 15][k] + r.get([1, 1, 1, 2, 2, 4][k])
        };
        if run > n - done {
            return None;
        }
        for i in done..done + run {
            put(i, bit)
        }
        done += run;
        if done == n {
            return Some(());
        }
        bit = if run == 4129 && !old { r.flag() } else { !bit }
    }
}
/// One component of a motion vector.
fn component(r: &mut Reader, plain: bool) -> i8 {
    if plain {
        let v = r.get(5) as i8;
        return if r.flag() { -v } else { v };
    }
    let v = match r.get(3) {
        0 => return 0,
        1 => return 1,
        2 => return -1,
        3 => 2,
        4 => 3,
        5 => 4 + r.get(2),
        6 => 8 + r.get(3),
        _ => 16 + r.get(4),
    } as i8;
    if r.flag() { -v } else { v }
}
impl Decoder {
    pub fn new(private: &[u8], w: usize, h: usize) -> Option<Self> {
        let mut d = Self::default();
        d.configure(private, w, h)?;
        Some(d)
    }
    fn configure(&mut self, private: &[u8], w: usize, h: usize) -> Option<()> {
        let setup = if private.starts_with(b"VP3") {
            Setup::vp3(w, h)?
        } else {
            Setup::new(private)?
        };
        self.map = Map::new(&setup);
        let n = self.map.order.len();
        self.coded = vec![false; n];
        self.modes = vec![0; n];
        self.moves = vec![[0; 2]; n];
        self.levels = vec![0; n];
        self.counts = vec![0; n];
        self.values = vec![[0; 64]; n];
        self.setup = Some(setup);
        self.last = None;
        self.golden = None;
        Some(())
    }
    /// Another stream follows in the same file.
    pub fn change(&mut self, private: &[u8]) {
        if headers(private).is_some() {
            self.configure(private, 0, 0);
        }
    }
    pub fn reset(&mut self) {
        self.last = None;
        self.golden = None
    }
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        m.room()?;
        if !data.is_empty() {
            let done = self.decode(data);
            if done.is_none() && (!m.recovery || self.last.is_none()) {
                return None;
            }
        }
        let s = self.setup.as_ref()?;
        let planes = self.last.as_ref()?;
        let [x, top, w, h] = s.window;
        let factors = s.chroma.factors()?;
        let mut out = Vec::with_capacity(s.chroma.samples(w, h));
        for (p, plane) in planes.iter().enumerate() {
            let (dx, dy) = if p == 0 { (1, 1) } else { factors };
            let (cols, rows, _) = self.map.planes[p];
            let width = cols * 8;
            for y in top / dy..top / dy + h.div_ceil(dy) {
                let start = (rows * 8 - 1 - y) * width + x / dx;
                out.extend_from_slice(&plane[start..start + w.div_ceil(dx)])
            }
        }
        let mut signal = m.signal;
        if signal.primaries == 0 && signal.matrix == 0 {
            signal = s.signal
        }
        m.picture_sized(out.into(), 8, s.chroma, signal, (w, h))
    }
    fn decode(&mut self, data: &[u8]) -> Option<()> {
        let s = self.setup.as_ref()?;
        let map = &self.map;
        let mut r = Reader(Bits::new(data));
        let r = &mut r;
        // Headers have the first bit set.
        if !s.old && r.flag() {
            return None;
        }
        let intra = !r.flag();
        if s.old {
            r.get(1);
        }
        let mut q = vec![r.get(6)];
        while !s.old && q.len() < 3 && r.flag() {
            q.push(r.get(6))
        }
        if intra {
            if s.old {
                // Sizes in macroblocks and the version.
                r.get(13);
            }
            if r.get(3) != 0 {
                return None;
            }
        } else if self.last.is_none() || self.golden.is_none() {
            return None;
        }
        self.coded.fill(intra);
        self.modes.fill(intra as u8);
        if !intra {
            let n = map.supers.len() - 1;
            let mut partly = vec![false; n];
            runs(r, n, true, s.old, |i, v| partly[i] = v)?;
            let whole: Vec<usize> = (0..n).filter(|&i| !partly[i]).collect();
            let blocks = |i: usize| map.supers[i] as usize..map.supers[i + 1] as usize;
            let coded = &mut self.coded;
            runs(r, whole.len(), true, s.old, |i, v| {
                for &b in &map.order[blocks(whole[i])] {
                    coded[b as usize] = v
                }
            })?;
            let some: Vec<u32> = (0..n)
                .filter(|&i| partly[i])
                .flat_map(|i| map.order[blocks(i)].iter().copied())
                .collect();
            runs(r, some.len(), false, s.old, |i, v| {
                coded[some[i] as usize] = v
            })?;
            self.motion(r)?
        }
        let s = self.setup.as_ref()?;
        let map = &self.map;
        let order = map.order.iter().copied();
        let list: Vec<u32> = order.filter(|&b| self.coded[b as usize]).collect();
        self.levels.fill(0);
        for level in 0..q.len() as u8 - 1 {
            let part: Vec<u32> = list
                .iter()
                .copied()
                .filter(|&b| self.levels[b as usize] == level)
                .collect();
            let levels = &mut self.levels;
            runs(r, part.len(), true, s.old, |i, v| {
                levels[part[i] as usize] += v as u8
            })?
        }
        self.tokens(r, &list)?;
        // A little beyond the end is harmless, more means damage.
        if r.0.pos > data.len() * 8 + 64 {
            return None;
        }
        self.direct();
        let planes = self.rebuild(&q, intra)?;
        let planes = std::sync::Arc::new(planes);
        if intra {
            self.golden = Some(planes.clone())
        }
        self.last = Some(planes);
        Some(())
    }
    /// Coding modes and motion of the macroblocks.
    fn motion(&mut self, r: &mut Reader) -> Option<()> {
        const MODES: [[u8; 8]; 6] = [
            [3, 4, 2, 0, 1, 5, 6, 7],
            [3, 4, 0, 2, 1, 5, 6, 7],
            [3, 2, 4, 0, 1, 5, 6, 7],
            [3, 2, 0, 4, 1, 5, 6, 7],
            [0, 3, 4, 2, 1, 5, 6, 7],
            [0, 5, 3, 4, 2, 1, 6, 7],
        ];
        let map = &self.map;
        let scheme = r.get(3);
        let mut list = [0; 8];
        match scheme {
            0 => {
                for mode in 0..8 {
                    list[r.get(3)] = mode
                }
            }
            7 => (),
            n => list = MODES[n - 1],
        }
        for (four, colour) in &map.squares {
            let mut mode = 0;
            if four.iter().any(|&b| self.coded[b as usize]) {
                mode = match scheme {
                    7 => r.get(3) as u8,
                    _ => list[r.ones(7)],
                }
            }
            for &b in four.iter().chain(&colour[..map.colour]) {
                self.modes[b as usize] = mode
            }
        }
        let plain = r.flag();
        let mut last = [[0i8; 2]; 2];
        for (four, colour) in &map.squares {
            let mode = self.modes[four[0] as usize];
            let mut read = || [component(r, plain), component(r, plain)];
            if mode == FOUR {
                let mut v = [[0i8; 2]; 4];
                last[1] = last[0];
                for (v, &b) in v.iter_mut().zip(four) {
                    if self.coded[b as usize] {
                        *v = read();
                        last[0] = *v
                    }
                    self.moves[b as usize] = *v
                }
                let half = map.colour / 2;
                for (i, &b) in colour[..map.colour].iter().enumerate() {
                    let mean = |c: usize| {
                        let (sum, n) = match half {
                            1 => (v.iter().map(|v| v[c] as i32).sum::<i32>(), 4),
                            2 => {
                                let row = i % 2 * 2;
                                (v[row][c] as i32 + v[row + 1][c] as i32, 2)
                            }
                            _ => (v[i % 4][c] as i32, 1),
                        };
                        // Halves go away from zero.
                        ((sum.abs() + n / 2) / n * sum.signum()) as i8
                    };
                    self.moves[b as usize] = [mean(0), mean(1)]
                }
                continue;
            }
            let v = match mode {
                2 => {
                    last = [read(), last[0]];
                    last[0]
                }
                3 => last[0],
                4 => {
                    last.swap(0, 1);
                    last[0]
                }
                6 => read(),
                _ => [0; 2],
            };
            for &b in four.iter().chain(&colour[..map.colour]) {
                self.moves[b as usize] = v
            }
        }
        Some(())
    }
    /// Coefficients of all blocks, one position after the other.
    fn tokens(&mut self, r: &mut Reader, list: &[u32]) -> Option<()> {
        let trees = &self.setup.as_ref()?.trees;
        let luma = self.map.planes[1].2 as u32;
        for &b in list {
            self.values[b as usize] = [0; 64];
            self.counts[b as usize] = 0
        }
        // Blocks that go on, and their next positions.
        let mut open: Vec<(u32, u8)> = list.iter().map(|&b| (b, 0)).collect();
        let mut left = 0usize;
        let mut tables = [0; 2];
        for at in 0..64u8 {
            if at < 2 {
                tables = [r.get(4), r.get(4)]
            }
            let group = 16 * [1, 6, 15, 28].iter().filter(|&&n| at >= n).count();
            let pair = tables.map(|t| &trees[group + t]);
            let total = open.len();
            let mut kept = 0;
            for i in 0..total {
                let (b, next) = open[i];
                if next > at {
                    open[kept] = (b, next);
                    kept += 1;
                    continue;
                }
                let place = b as usize;
                self.counts[place] = at;
                if left > 0 {
                    left -= 1;
                    continue;
                }
                let token = pair[(b >= luma) as usize].next(r);
                let (zeros, value) = match token {
                    0..=2 => {
                        left = token as usize;
                        continue;
                    }
                    3..=5 => {
                        left = (1 << (token - 1)) - 1 + r.get(token as usize - 1);
                        continue;
                    }
                    6 => {
                        left = r.get(12);
                        if left == 0 {
                            left = usize::MAX
                        }
                        left -= 1;
                        continue;
                    }
                    7 | 8 => (r.get(if token == 7 { 3 } else { 6 }) + 1, 0),
                    9 => (0, 1),
                    10 => (0, -1),
                    11 => (0, 2),
                    12 => (0, -2),
                    13..=16 => (0, r.signed(token - 10)),
                    17..=22 => {
                        let k = token as usize - 17;
                        let minus = r.flag();
                        let v = [7, 9, 13, 21, 37, 69][k] + r.get([1, 2, 3, 4, 5, 9][k]) as i16;
                        (0, if minus { -v } else { v })
                    }
                    23..=27 => (token as usize - 22, r.signed(1)),
                    28 | 29 => {
                        let v = r.signed(1);
                        let few = token == 28;
                        (if few { 6 + r.get(2) } else { 10 + r.get(3) }, v)
                    }
                    _ => {
                        let minus = r.flag();
                        let v = 2 + r.get(1) as i16;
                        let zeros = if token == 30 { 1 } else { 2 + r.get(1) };
                        (zeros, if minus { -v } else { v })
                    }
                };
                let mut next = at as usize + zeros;
                if value != 0 {
                    *self.values[place].get_mut(next)? = value;
                    next += 1;
                    self.counts[place] = next as u8
                } else if next > 64 {
                    return None;
                }
                if next < 64 {
                    open[kept] = (b, next as u8);
                    kept += 1
                }
            }
            open.truncate(kept)
        }
        Some(())
    }
    /// Add the predictions of the first coefficients.
    fn direct(&mut self) {
        for (w, h, first) in self.map.planes {
            let mut last = [0i32; 3];
            for y in 0..h {
                for x in 0..w {
                    let b = first + y * w + x;
                    if !self.coded[b] {
                        continue;
                    }
                    let kind = REFERENCE[self.modes[b] as usize];
                    let near = |usable: bool, at: usize| {
                        let good =
                            usable && self.coded[at] && REFERENCE[self.modes[at] as usize] == kind;
                        good.then(|| self.values[at][0] as i32)
                    };
                    let l = near(x > 0, b.wrapping_sub(1));
                    let dl = near(x > 0 && y > 0, b.wrapping_sub(w + 1));
                    let d = near(y > 0, b.wrapping_sub(w));
                    let dr = near(y > 0 && x + 1 < w, b.wrapping_sub(w).wrapping_add(1));
                    let guess = match (l, dl, d, dr) {
                        (None, None, None, None) => last[kind as usize],
                        (Some(l), Some(dl), Some(d), _) => {
                            let v = (29 * (l + d) - 26 * dl) / 32;
                            if (v - d).abs() > 128 {
                                d
                            } else if (v - l).abs() > 128 {
                                l
                            } else if (v - dl).abs() > 128 {
                                dl
                            } else {
                                v
                            }
                        }
                        (Some(l), _, _, Some(dr)) => (75 * l + 53 * dr) / 128,
                        (Some(l), _, Some(d), None) => (l + d) / 2,
                        (Some(l), ..) => l,
                        (None, Some(dl), Some(d), Some(dr)) => (3 * (dl + dr) + 10 * d) / 16,
                        (None, Some(dl), None, Some(dr)) => (dl + dr) / 2,
                        (None, _, Some(d), _) => d,
                        (None, Some(dl), None, None) => dl,
                        (None, None, None, Some(dr)) => dr,
                    };
                    let v = (self.values[b][0] as i32 + guess) as i16;
                    self.values[b][0] = v;
                    last[kind as usize] = v as i32
                }
            }
        }
    }
    fn rebuild(&self, q: &[usize], intra: bool) -> Option<Planes> {
        let s = self.setup.as_ref()?;
        let limit = s.limits[q[0]] as i32;
        let factors = s.chroma.factors()?;
        let plane = |p: usize| {
            let (cols, rows, first) = self.map.planes[p];
            let width = cols * 8;
            let mut out = match &self.last {
                Some(last) if !intra => last[p].clone(),
                _ => vec![0; width * rows * 8],
            };
            for y in 0..rows {
                for x in 0..cols {
                    let b = first + y * cols + x;
                    if !self.coded[b] {
                        continue;
                    }
                    let mode = self.modes[b];
                    let place = (x * 8, y * 8);
                    let mut pixels = [[128u8; 8]; 8];
                    let reference = match REFERENCE[mode as usize] {
                        0 => None,
                        1 => self.last.as_ref(),
                        _ => self.golden.as_ref(),
                    };
                    if let Some(from) = reference {
                        let v = self.moves[b];
                        // Chroma of half the size has quarters of a sample.
                        let shift = |c: usize| {
                            let double = p > 0 && [factors.0, factors.1][c] == 2;
                            1 + double as i32
                        };
                        predict(&from[p], width, place, v, [shift(0), shift(1)], &mut pixels)
                    }
                    let set = ((mode != 1) as usize * 3 + p) * 64;
                    let values = &self.values[b];
                    let dc = values[0] as i32 * s.matrices[set + q[0]][0] as i32;
                    let mut rest = [[0i16; 8]; 8];
                    if self.counts[b] < 2 {
                        let v = ((dc + 15) >> 5) as i16;
                        rest = [[v; 8]; 8]
                    } else {
                        let matrix = &s.matrices[set + q[self.levels[b] as usize]];
                        for (i, &v) in values.iter().enumerate().take(self.counts[b] as usize) {
                            let c = ZIGZAG[i] as usize;
                            rest[c / 8][c % 8] = (v as i32 * matrix[c] as i32) as i16
                        }
                        rest[0][0] = dc as i16;
                        transform(&mut rest)
                    }
                    for (i, (pixels, rest)) in pixels.iter().zip(&rest).enumerate() {
                        let start = (place.1 + i) * width + place.0;
                        for ((o, &p), &r) in out[start..start + 8].iter_mut().zip(pixels).zip(rest)
                        {
                            *o = (p as i32 + r as i32).clamp(0, 255) as u8
                        }
                    }
                }
            }
            if limit > 0 {
                self.smooth(&mut out, p, limit)
            }
            out
        };
        // Luma has most of the work.
        if s.cols * s.rows > 600 {
            return std::thread::scope(|scope| {
                let one = scope.spawn(|| plane(1));
                let two = scope.spawn(|| plane(2));
                Some([plane(0), one.join().ok()?, two.join().ok()?])
            });
        }
        Some([plane(0), plane(1), plane(2)])
    }
    /// Filter the edges of coded blocks.
    fn smooth(&self, out: &mut [u8], p: usize, limit: i32) {
        let (cols, rows, first) = self.map.planes[p];
        let width = cols * 8;
        // `at` is the second sample before the edge, `step` leads across it.
        let mut edge = |at: usize, step: usize, along: usize| {
            for i in 0..8 {
                let at = at + i * along;
                let [a, b, c, d] = [0, 1, 2, 3].map(|k| out[at + k * step] as i32);
                let v = (a - 3 * b + 3 * c - d + 4) >> 3;
                let size = v.abs();
                let v = (size.min(2 * limit - size)).max(0) * v.signum();
                out[at + step] = (b + v).clamp(0, 255) as u8;
                out[at + 2 * step] = (c - v).clamp(0, 255) as u8
            }
        };
        for y in 0..rows {
            for x in 0..cols {
                let b = first + y * cols + x;
                if !self.coded[b] {
                    continue;
                }
                let at = y * 8 * width + x * 8;
                if x > 0 {
                    edge(at - 2, 1, width)
                }
                if y > 0 {
                    edge(at - 2 * width, width, 1)
                }
                if x + 1 < cols && !self.coded[b + 1] {
                    edge(at + 6, 1, width)
                }
                if y + 1 < rows && !self.coded[b + cols] {
                    edge(at + 6 * width, width, 1)
                }
            }
        }
    }
}
/// Copy a block, or the mean of two where the motion has a fraction.
fn predict(
    from: &[u8],
    width: usize,
    (x, y): (usize, usize),
    v: [i8; 2],
    shift: [i32; 2],
    out: &mut [[u8; 8]; 8],
) {
    let height = from.len() / width;
    let part = |away: bool| {
        [0, 1].map(|c| {
            let n = v[c] as i32;
            let up = if away { (1 << shift[c]) - 1 } else { 0 };
            ((n.abs() + up) >> shift[c]) * n.signum()
        })
    };
    let (near, far) = (part(false), part(true));
    let load = |[dx, dy]: [i32; 2]| -> [[u8; 8]; 8] {
        let (x, y) = (x as i32 + dx, y as i32 + dy);
        let mut b = [[0; 8]; 8];
        if x >= 0 && y >= 0 && x as usize + 8 <= width && y as usize + 8 <= height {
            for (i, row) in b.iter_mut().enumerate() {
                let start = (y as usize + i) * width + x as usize;
                row.copy_from_slice(&from[start..start + 8])
            }
        } else {
            for (i, row) in b.iter_mut().enumerate() {
                let y = (y + i as i32).clamp(0, height as i32 - 1) as usize;
                for (k, v) in row.iter_mut().enumerate() {
                    let x = (x + k as i32).clamp(0, width as i32 - 1) as usize;
                    *v = from[y * width + x]
                }
            }
        }
        b
    };
    *out = load(near);
    if near != far {
        let other = load(far);
        for (a, b) in out.iter_mut().flatten().zip(other.iter().flatten()) {
            *a = ((*a as u16 + *b as u16) >> 1) as u8
        }
    }
}
/// The exact transform of the format, first along rows, then along columns.
fn transform(b: &mut [[i16; 8]; 8]) {
    // Each lane is one row or column.
    type V = [i32; 8];
    fn step(y: [V; 8]) -> [V; 8] {
        let mut x = [[0i32; 8]; 8];
        for i in 0..8 {
            let y = [0, 1, 2, 3, 4, 5, 6, 7].map(|k: usize| y[k][i]);
            let c = |k: i32, v: i32| (k * v) >> 16;
            let short = |v: i32| v as i16 as i32;
            const C: [i32; 8] = [0, 64277, 60547, 54491, 46341, 36410, 25080, 12785];
            let t0 = c(C[4], short(y[0] + y[4]));
            let t1 = c(C[4], short(y[0] - y[4]));
            let t2 = c(C[6], y[2]) - c(C[2], y[6]);
            let t3 = c(C[2], y[2]) + c(C[6], y[6]);
            let t4 = c(C[7], y[1]) - c(C[1], y[7]);
            let t5 = c(C[3], y[5]) - c(C[5], y[3]);
            let t6 = c(C[5], y[5]) + c(C[3], y[3]);
            let t7 = c(C[1], y[1]) + c(C[7], y[7]);
            let (t4, t5) = (t4 + t5, c(C[4], short(t4 - t5)));
            let (t7, t6) = (t7 + t6, c(C[4], short(t7 - t6)));
            let (t0, t3) = (t0 + t3, t0 - t3);
            let (t1, t2) = (t1 + t2, t1 - t2);
            let (t6, t5) = (t6 + t5, t6 - t5);
            let all = [
                t0 + t7,
                t1 + t6,
                t2 + t5,
                t3 + t4,
                t3 - t4,
                t2 - t5,
                t1 - t6,
                t0 - t7,
            ];
            for (x, v) in x.iter_mut().zip(all) {
                x[i] = short(v)
            }
        }
        x
    }
    let columns = std::array::from_fn(|c| std::array::from_fn(|r| b[r][c] as i32));
    let half = step(columns);
    // Now lanes are rows; turn them so that columns are lanes.
    let rows = std::array::from_fn(|r| std::array::from_fn(|c| half[c][r]));
    let done = step(rows);
    for (o, v) in b.iter_mut().zip(&done) {
        for (o, v) in o.iter_mut().zip(v) {
            *o = ((v + 8) >> 4) as i16
        }
    }
}
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const LIMITS: [u8; 64] = [
    30, 25, 20, 20, 15, 15, 14, 14, 13, 13, 12, 12, 11, 11, 10, 10, 9, 9, 8, 8, 7, 7, 7, 7, 6, 6,
    6, 6, 5, 5, 5, 5, 4, 4, 4, 4, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0,
];
const AC: [usize; 64] = [
    500, 450, 400, 370, 340, 310, 285, 265, 245, 225, 210, 195, 185, 180, 170, 160, 150, 145, 135,
    130, 125, 115, 110, 107, 100, 96, 93, 89, 85, 82, 75, 74, 70, 68, 64, 60, 57, 56, 52, 50, 49,
    45, 44, 43, 40, 38, 37, 35, 33, 32, 30, 29, 28, 25, 24, 22, 21, 19, 18, 17, 15, 13, 12, 10,
];
const DC: [usize; 64] = [
    220, 200, 190, 180, 170, 170, 160, 160, 150, 150, 140, 140, 130, 130, 120, 120, 110, 110, 100,
    100, 90, 90, 90, 80, 80, 80, 70, 70, 70, 60, 60, 60, 60, 50, 50, 50, 50, 40, 40, 40, 40, 40,
    30, 30, 30, 30, 30, 30, 30, 20, 20, 20, 20, 20, 20, 20, 20, 10, 10, 10, 10, 10, 10, 10,
];
const BASES: [[u8; 64]; 3] = [
    [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69,
        56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 58, 68, 109, 103, 77, 24, 35, 55, 64, 81,
        104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ],
    [
        17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99,
        99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
        99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    ],
    [
        16, 16, 16, 20, 24, 28, 32, 40, 16, 16, 20, 24, 28, 32, 40, 48, 16, 20, 24, 28, 32, 40, 48,
        64, 20, 24, 28, 32, 40, 48, 64, 64, 24, 28, 32, 40, 48, 64, 64, 64, 28, 32, 40, 48, 64, 64,
        64, 96, 32, 40, 48, 64, 64, 64, 96, 128, 40, 48, 64, 64, 64, 96, 128, 128,
    ],
];
/// Codes of VP3 in ascending order: lengths as letters, a for none, and tokens
/// as digits, then letters from ten on.
const TOKENS: [(&[u8; 32], &[u8; 32]); 80] = [
    (
        b"ddfghijmmlkeeeeeggfhijkllgfeffee",
        b"kj7u13sq86techdlongvp245r0mifba9",
    ),
    (
        b"ddeeeefginnmllljheeffeeefhhhikkj",
        b"kjbceh073t8q65sp1dlgmia9funov4r2",
    ),
    (
        b"ddeeeeghiifeeffefiklllmoonkhhhee",
        b"kjbceh1u23gld0mifvpr65qt8s4o7na9",
    ),
    (
        b"eeefggddeeehjkknnmlkjgfeeehhhiif",
        b"0hel7na9bck3p65t8sqr41gidjmuov2f",
    ),
    (
        b"ejjihggjknnmliheeeeeeddggfeeghhf",
        b"f5pmvo7r6t8sq42h0ebcj9alngid13uk",
    ),
    (
        b"efggeeeefjjnnmlkkkhgeeeddfhhiihe",
        b"f173hjeikr5t8sqp6mlncb09ag2u4vod",
    ),
    (
        b"deegggjjihefggffeeeghjknoomlifdd",
        b"dhiuo2r6lve1k3gjcb0n75p8tmsq4fa9",
    ),
    (
        b"cffghijjfeggfeehhkmnooljihfffeed",
        b"a3jo75l6gen21bck4ps8tmqrvuihfd09",
    ),
    (
        b"ffeeggfeeeggfggfhillkjgfddegiihf",
        b"t70dqjeocbh1si8pkl654mfva9nr32gu",
    ),
    (
        b"efkkjihgeeggfeeehhgfggfddegiihgg",
        b"u7654m3gdojqe0cb2khpifva9n1l8tsr",
    ),
    (
        b"hhgfeggfffeggggeeefkkjihgeggggdd",
        b"m82vot3pu1ng7jqdcbe654lkh0sirfa9",
    ),
    (
        b"dhhgffghkkjieggggeffeehhgggggfdd",
        b"04lufpt765m8nqjg2d1ecbkvh3irsoa9",
    ),
    (
        b"cdffgggiiheegikkjhggfggffhhhiifd",
        b"90e3qih8lucbf765m4srop21ntjgvkda",
    ),
    (
        b"cdfffghiieeggggfgkkjihfhhjjihffd",
        b"902eohtl5cbs4frnp6m8uj3gq7vkid1a",
    ),
    (
        b"cdeeeefgiijjjkkfhhhhfhiigghhghhd",
        b"9031cbnful76vm825jgqditkoehs4pra",
    ),
    (
        b"cceeggjjimmlkjihheffhhhiifgiihfe",
        b"a9cbf5utsm87vlqjg324ioh6pderkn10",
    ),
    (
        b"eeeefhhgffeeeeefhhijlnoomkheeffe",
        b"fbcl0q1omuea9hdnspr2t58643vkig7j",
    ),
    (
        b"eeeegghiigeeffeeeeghimmmmkjfeffe",
        b"f7bc1vqr2mheu09akdop365t84slignj",
    ),
    (
        b"fggeeeeeeehhggiimnnlkjieeeeffeff",
        b"lp1fk7bche3mvor26t854sqa9jiu0dgn",
    ),
    (
        b"hhimmlkjhggeeeeeeeghhfeeggfeeeff",
        b"srm86t542l1fn7bhcjpq3kievoua9dg0",
    ),
    (
        b"eeeeeeehhhhggeeefiklnnmjhgefggee",
        b"ufh07inlr2qp1cbegs5m86t43kdjvoa9",
    ),
    (
        b"deghhfeffeeeeefjlnnmkihhhefggffe",
        b"9u3srv7oj0cbengl6m8t542kqdip1hfa",
    ),
    (
        b"ddffggfffefgkmnnljiheeeeeffiihgf",
        b"a9ipqj1vheo368mlt5krcbd0nf74s2gu",
    ),
    (
        b"dddfggefghheefffggffeinnnnlkjhgf",
        b"0a93rgdvh4sbco7pq21enjk8mlt65ifu",
    ),
    (
        b"deefghijlnnmkeffggfeeeehhgfeggfe",
        b"9o7hjk23465mlepfrtsudcb81gvniq0a",
    ),
    (
        b"ddghmmlkjifeggfeeefhiigeeggfeggf",
        b"a9rk65m4l8pej1f0udvt32qcbsg7niho",
    ),
    (
        b"dghmmlkjifffeggfeggfeeeghhfeffee",
        b"928m65l4k1fqotisdgrpucbhj3v07ena",
    ),
    (
        b"eedddffglmmkjihfeggffiihgfffhhge",
        b"cba9n7e36ml5k4i1oftsq8jgrduph2v0",
    ),
    (
        b"ddehhhhfddeggffffggginnmlkjhggff",
        b"a9p4ighs0not2dqu1r738ml6k5jfevcb",
    ),
    (
        b"ddefggddefffggfffhhgfiimnnlkjjjg",
        b"a91dt7n0ou3sevcbqf4rpghkml6j58i2",
    ),
    (
        b"dddklmmjihgfedefhijjgfffggfghhff",
        b"a9njkmlih5eu10osfg86v2cb4rqdt73p",
    ),
    (
        b"dddehknnnooljigfdefghheffggfhhgf",
        b"0a9othmlikj8gfrcn1bd7e32qs546vup",
    ),
    (
        b"fggeeeegijjhfeeeeeeefhimmlkjgffe",
        b"osln7fhp2m810jbc9aiekqr654t3vugd",
    ),
    (
        b"eggfeeeefhiigeeeeghinnmlkjfeeffe",
        b"u1sohfinvr3lp7cbekq265m4t8g9aj0d",
    ),
    (
        b"deeeffeehikmnnljgfeiihgfeeeefghh",
        b"df0uovn7k845m6ltsge32rpibca9hjq1",
    ),
    (
        b"effddfggeeffeeeeflmnnkjihgghijjf",
        b"uig9avq10ehonbcdf56ml4k3jpsr2t87",
    ),
    (
        b"eeddfgklmnnjihffghiifggfeeeeeggf",
        b"ue9apik56ml4t3vfr28jsqgodcb0nh17",
    ),
    (
        b"deffddeffgiiknnnnljiggeefffhhhhe",
        b"0uvp9ad17rt8jk6ml54iqfbcesohg23n",
    ),
    (
        b"dffffdddjmmmnnkiiigggeefffgiihff",
        b"n7vep0a9iml6kj58hgrq2bc1us3t4fod",
    ),
    (
        b"defijmnnnnmllhgdeeddffggfgiihfff",
        b"n1df8ikjmlhg67r0bc9a2uq4pv5te3so",
    ),
    (
        b"ddffeeggfeehhgffijnnnoolkhgeeffe",
        b"a9qfo7ghpud18rv0j2ml465k3itcbesn",
    ),
    (
        b"ddeeeehhgfefgknnnnljihfghheefgge",
        b"9nsodu2i1e0pf465mlkj3gvrh8cb7tqa",
    ),
    (
        b"dehjmmmnnkigfdefffhhhheeefffggee",
        b"9uh4ml5k6ji81noqtvg32fsbc7pder0a",
    ),
    (
        b"ddddfggefffffhjlnnnookjjgefghhff",
        b"na90re2odqut1f4jml5k6ihgvsp783cb",
    ),
    (
        b"dddeeffhijkloooppmgfdfghhggfefgg",
        b"na91o3q4fghiml6kj5vt0p7e8dubsc2r",
    ),
    (
        b"dddegijknnoooolhggeffdfghhfffgge",
        b"s9ao4f5gmli6kjhe7d12p0tu8vcb3rqn",
    ),
    (
        b"dddggfffdeffejlmnnlnnmihgfghiife",
        b"sa9du4pt01cb3f6ikjgmlhevq2r758on",
    ),
    (
        b"dfjjkmnnnnnnjhgedddggffgiiheffee",
        b"3pe6fgihkjml8dt4a09qrcb57vu1o2ns",
    ),
    (
        b"dgghhgeeffffeeefggeeikmnnljhgfee",
        b"9t1k8q07goviunehjpbc245m6l3rsfda",
    ),
    (
        b"ddeggfhmmmmkjihhfefggfggeeeeeggf",
        b"a9eirs365mlk4j28fuvqtogh0ndcb1p7",
    ),
    (
        b"ddgikmmmmjhffggffeghhfeggfeffeee",
        b"a9345k6mlj8fphg1suri2vdtqon7ecb0",
    ),
    (
        b"hhgfffdddeffilnnnnkjhgggeefggffe",
        b"8hfv7p09ades4jk6ml5ig23rcb1tqoun",
    ),
    (
        b"dfiklnnnnjiihhffdddffeeggggffggf",
        b"nqhi6kjml58g4f3p9a0subc7rtedov21",
    ),
    (
        b"dggfffdddeggfeeggffjnnnoollljjhg",
        b"n74up2a901tvdcbrq3o8mlikjhg6f5es",
    ),
    (
        b"dghinnnnnnnnkjfedfhhgeddfggeeggf",
        b"nv7ekjmlg8ihf6430pt5u1a92sdbcrqo",
    ),
    (
        b"deffefhhgdddeefiknnnoomoooojhhhe",
        b"04o51pqvrna9cb27uml8gfeihkjt6sd3",
    ),
    (
        b"ffeddeegmmmnnkjihfggfefghiiffeee",
        b"qto9aud8ml5k64j3hp1fe0vrgi27scbn",
    ),
    (
        b"dddeffeffeehhgffgiknoooonljhefgg",
        b"9a0oq1s7pbcf3eud8g45k6mljih2ntrv",
    ),
    (
        b"ddffffdeggfeeeefgijkloonoppnhggf",
        b"9aruqd0t32pcbsn1vf4ghml56kjie78o",
    ),
    (
        b"eeffeddfghjnnnnlnnmlifggdeeehhgf",
        b"cb2q19a3uefi6kj5mlhg4pd80sntv7ro",
    ),
    (
        b"efghhdddeedeggffffjklooooooooihg",
        b"3p4u7ta9ns018r2ocbe5fkjmlg6ihvdq",
    ),
    (
        b"eedhiigfeffjknnnnnnnooihgggdeedd",
        b"n2tdvuroscb5eihkjml6gf78p4q031a9",
    ),
    (
        b"cdfggedfggghjnnnnlnnooooljkkfeed",
        b"93nrq204ocbp5e6gfvmlihkju8d7st1a",
    ),
    (
        b"cccehhjjijknooooooooooooooiffgge",
        b"a903cbonr5p687mlvuihkjedgfqt2s41",
    ),
    (
        b"deeddfffffhjmnnnnmkigeeehhhhffgg",
        b"0sd9a1epv7g46kjml5ihrcbn832fuoqt",
    ),
    (
        b"fffhmmnnnnkkkigdddeffggfeeffeggf",
        b"qv74mli6kj5hgfea90spu82dncotbr31",
    ),
    (
        b"ddeeffedfghjnnnnnnnnkieggfeegggg",
        b"9a1tdps03845kjmlg6ihfenvrocb7uq2",
    ),
    (
        b"emmmmmmmnnjihhhfeeddeedefghhefgg",
        b"3ihkjml6gfe5v7upcb9a1s0n248dtoqr",
    ),
    (
        b"dfhikknnnnnnnookgedddeffefghheff",
        b"tp8dv6ihkjmlegf7rn0a9soc3bq5u124",
    ),
    (
        b"ddeeddgjnnnnnnnnlmooooiiifggggdd",
        b"n34120oqhgjid7fe6ulkvmp8rtcbs5a9",
    ),
    (
        b"ddeeddgjnnnnnnnnlmooooiiifggggdd",
        b"n34120oqhgjid7fe6ulkvmp8rtcbs5a9",
    ),
    (
        b"ddeeddgjnnnnnnnnlmooooiiifggggdd",
        b"n34120oqhgjid7fe6ulkvmp8rtcbs5a9",
    ),
    (
        b"ddeffdghmnnnnmkjjjfeeeffffgghhge",
        b"a9o7q02f6kjml5i4hg1scbdputer38vn",
    ),
    (
        b"ffeddefggeedeehikloooooonjgfgggg",
        b"d31a9tpv8cb0sne4ghi6kjml5f7oru2q",
    ),
    (
        b"ggfeddeeggfeeedfhjknnnnnoomigfgg",
        b"v7ps9acbu82tn10o4f5kjml6ihger3dq",
    ),
    (
        b"eefghheefggeedegijnnnnmooookhfdd",
        b"cbpdu7s3o4rnt01qv5g6ihfkjmle829a",
    ),
    (
        b"ceeiihgggeffedfiknnnnnoooonjhged",
        b"9s2u78roptbc30ndvihkj6gfmle5q41a",
    ),
    (
        b"defggccdgggmnoolloooooooojiijkke",
        b"12tcb9a0n4su6fe7dlkvmhgji5pro8q3",
    ),
    (
        b"cdegknnnnnoooooojjoooooooolkhfcc",
        b"01345edgf687rqvucbmlpoihkjnts2a9",
    ),
    (
        b"cccehhjjijknooooooooooooooiffgge",
        b"a903cbonr5p687mlvuihkjedgfqt2s41",
    ),
];

#[cfg(test)]
mod tests;
