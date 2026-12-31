// Theora 3.2 and VP3.1, after the Theora specification. Rows count upwards
// from the bottom of the picture, as they do there.
use crate::{
    Media,
    color::{Chroma, Signal},
    flac::Bits,
};

mod coefficients;
mod motion;
mod rebuild;
mod setup;
mod vp3;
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
impl Tree {
    /// `leaf` tells whether a code ends here and its token.
    fn new(mut leaf: impl FnMut() -> Option<i16>) -> Option<Self> {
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

fn prefixed(private: &[u8]) -> Option<[&[u8]; 3]> {
    let mut rest = private;
    let mut next = || {
        let n = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]) as usize;
        let packet = rest.get(2..2 + n)?;
        rest = &rest[2 + n..];
        Some(packet)
    };
    Some([next()?, next()?, next()?])
}
/// The three packets of a Theora header, joined as in Matroska.
pub(crate) fn headers(private: &[u8]) -> Option<[&[u8]; 3]> {
    // Other containers put a length of two bytes before each packet.
    if private.starts_with(&[0, 42]) {
        return prefixed(private);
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

impl Reader<'_> {
    fn run_length(&mut self, long: bool) -> usize {
        if long {
            let k = self.ones(6);
            [1, 2, 4, 6, 10, 18, 34][k] + self.get([0, 1, 1, 2, 3, 4, 12][k])
        } else {
            let k = self.ones(5);
            [1, 3, 5, 7, 11, 15][k] + self.get([1, 1, 1, 2, 2, 4][k])
        }
    }
    fn next_bit(&mut self, run: usize, old: bool, bit: bool) -> bool {
        if run == 4129 && !old {
            self.flag()
        } else {
            !bit
        }
    }
    /// Decode a string of flags stored as run lengths.
    fn runs(
        &mut self,
        n: usize,
        long: bool,
        old: bool,
        mut put: impl FnMut(usize, bool),
    ) -> Option<()> {
        let mut done = 0;
        if n == 0 {
            return Some(());
        }
        let mut bit = self.flag();
        loop {
            let run = self.run_length(long);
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
            bit = self.next_bit(run, old, bit);
        }
    }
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
        m.picture_sized(out.into(), (8, s.chroma), signal, (w, h))
    }

    fn frame_type(&self, r: &mut Reader) -> Option<(bool, Vec<usize>)> {
        let s = self.setup.as_ref()?;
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

        self.validate_frame(r, intra, s.old)?;
        Some((intra, q))
    }

    fn validate_frame(&self, r: &mut Reader, intra: bool, old: bool) -> Option<()> {
        if intra {
            if old {
                // Sizes in macroblocks and the version.
                r.get(13);
            }
            if r.get(3) != 0 {
                return None;
            }
        } else if self.last.is_none() || self.golden.is_none() {
            return None;
        }
        Some(())
    }
    fn coded_blocks(&mut self, r: &mut Reader) -> Option<()> {
        let s = self.setup.as_ref()?;
        let map = &self.map;
        let n = map.supers.len() - 1;
        let mut partly = vec![false; n];
        r.runs(n, true, s.old, |i, v| partly[i] = v)?;
        let whole: Vec<usize> = (0..n).filter(|&i| !partly[i]).collect();
        let blocks = |i: usize| map.supers[i] as usize..map.supers[i + 1] as usize;
        let coded = &mut self.coded;
        r.runs(whole.len(), true, s.old, |i, v| {
            for &b in &map.order[blocks(whole[i])] {
                coded[b as usize] = v
            }
        })?;
        let some: Vec<u32> = (0..n)
            .filter(|&i| partly[i])
            .flat_map(|i| map.order[blocks(i)].iter().copied())
            .collect();
        r.runs(some.len(), false, s.old, |i, v| coded[some[i] as usize] = v)?;
        self.motion(r)
    }
    fn quantizers(&mut self, r: &mut Reader, q: &[usize]) -> Option<Vec<u32>> {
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
            r.runs(part.len(), true, s.old, |i, v| {
                levels[part[i] as usize] += v as u8
            })?
        }
        Some(list)
    }
    fn decode(&mut self, data: &[u8]) -> Option<()> {
        let mut r = Reader(Bits::new(data));
        let r = &mut r;

        let (intra, q) = self.frame_type(r)?;
        self.coded.fill(intra);
        self.modes.fill(intra as u8);
        if !intra {
            self.coded_blocks(r)?;
        }
        let list = self.quantizers(r, &q)?;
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
}

#[cfg(test)]
mod tests;
