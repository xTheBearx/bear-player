// FFV1 versions 0, 1 and 3, RFC 9043. Samples are coded without loss, with a
// range coder or Golomb codes. Slices are independent of each other.
use crate::{
    Media,
    color::{Chroma, Signal},
    flac::Bits,
};
type Tables = [[i16; 256]; 5];
type Probabilities = Vec<[u8; 32]>;
/// Range decoder with adaptive probabilities.
#[derive(Clone)]
struct Range<'a> {
    data: &'a [u8],
    pos: usize,
    low: u32,
    range: u32,
}
/// Next probability after a one and after a zero.
struct Steps([[u8; 256]; 2]);
impl Steps {
    fn new(delta: &[i32; 256]) -> Self {
        let one: [u8; 256] = std::array::from_fn(|i| (DEFAULT[i] as i32 + delta[i]) as u8);
        let zero = std::array::from_fn(|i| match i {
            0 => 0,
            _ => 0u8.wrapping_sub(one[256 - i]),
        });
        Self([zero, one])
    }
}
impl<'a> Range<'a> {
    fn new(data: &'a [u8]) -> Self {
        let byte = |i: usize| data.get(i).copied().unwrap_or(0) as u32;
        Self {
            data,
            pos: 2,
            low: (byte(0) << 8 | byte(1)).min(0xff00),
            range: 0xff00,
        }
    }
    #[inline(always)]
    fn bit(&mut self, state: &mut u8, steps: &Steps) -> bool {
        let part = (self.range * *state as u32) >> 8;
        self.range -= part;
        let one = self.low >= self.range;
        if one {
            self.low -= self.range;
            self.range = part
        }
        *state = steps.0[one as usize][*state as usize];
        // A probability of zero would leave nothing to divide.
        if self.range < 256 {
            self.range = (self.range << 8).max(256);
            self.low = self.low << 8 | self.data.get(self.pos).copied().unwrap_or(0) as u32;
            self.pos += 1
        }
        one
    }
    #[inline(always)]
    fn size(&mut self, s: &mut [u8; 32], steps: &Steps) -> Option<(i32, usize)> {
        let mut e = 0;
        while self.bit(&mut s[1 + e.min(9)], steps) {
            e += 1;
            if e > 30 {
                return None;
            }
        }
        let mut v = 1;
        for i in (0..e).rev() {
            v = v << 1 | self.bit(&mut s[22 + i.min(9)], steps) as i32
        }
        Some((v, e))
    }
    fn number(&mut self, s: &mut [u8; 32], steps: &Steps) -> Option<usize> {
        if self.bit(&mut s[0], steps) {
            return Some(0);
        }
        Some(self.size(s, steps)?.0 as usize)
    }
    #[inline(always)]
    fn signed(&mut self, s: &mut [u8; 32], steps: &Steps) -> Option<i32> {
        if self.bit(&mut s[0], steps) {
            return Some(0);
        }
        let (v, e) = self.size(s, steps)?;
        let negative = self.bit(&mut s[11 + e.min(10)], steps);
        Some(if negative { -v } else { v })
    }
    /// Too much was read for an intact slice.
    fn over(&self) -> bool {
        self.pos > self.data.len() + 8
    }
}
/// Adaptive state of a context in Golomb mode.
#[derive(Clone, Copy)]
struct Mean {
    drift: i32,
    error: i32,
    bias: i32,
    count: i32,
}
const FRESH: Mean = Mean {
    drift: 0,
    error: 4,
    bias: 0,
    count: 1,
};
impl Mean {
    #[inline(always)]
    fn read(&mut self, b: &mut Bits, bits: usize) -> Option<i32> {
        let mut k = 0;
        while self.count << k < self.error {
            k += 1
        }
        let word = b.peek();
        let zeros = word.leading_zeros() as usize;
        let n = if zeros < 12 {
            b.skip(zeros + 1 + k)?;
            zeros << k | ((word << (zeros + 1)) >> 1 >> (63 - k)) as usize
        } else {
            b.skip(12 + bits)?;
            ((word << 12) >> (64 - bits)) as usize + 11
        };
        let mut v = (n >> 1) as i32 ^ -((n & 1) as i32);
        if 2 * self.drift < -self.count {
            v = !v
        }
        let shift = 32 - bits;
        let out = (v + self.bias) << shift >> shift;
        self.update(v);
        Some(out)
    }
    fn update(&mut self, v: i32) {
        self.error += v.abs();
        self.drift += v;
        if self.count == 128 {
            self.count >>= 1;
            self.drift >>= 1;
            self.error >>= 1
        }
        self.count += 1;
        if self.drift <= -self.count {
            self.bias = (self.bias - 1).max(-128);
            self.drift = (self.drift + self.count).max(1 - self.count)
        } else if self.drift > 0 {
            self.bias = (self.bias + 1).min(127);
            self.drift = (self.drift - self.count).min(0)
        }
    }
}
/// The table of context steps, the number of contexts and their first
/// probabilities.
struct Set {
    tables: Box<Tables>,
    first: Probabilities,
}
struct Setup {
    version: usize,
    micro: usize,
    golomb: bool,
    steps: Steps,
    rgb: bool,
    depth: usize,
    chroma: bool,
    shift: [usize; 2],
    alpha: bool,
    grid: [usize; 2],
    sets: Vec<Set>,
    checked: bool,
}
mod setup;
impl Setup {
    fn planes(&self) -> usize {
        1 + 2 * self.chroma as usize + self.alpha as usize
    }
    /// Size of a plane in a region of the picture.
    fn size(&self, plane: usize, w: usize, h: usize) -> [usize; 2] {
        if self.chroma && (plane == 1 || plane == 2) {
            [
                w.div_ceil(1 << self.shift[0]),
                h.div_ceil(1 << self.shift[1]),
            ]
        } else {
            [w, h]
        }
    }
}
/// What a slice remembers from picture to picture.
#[derive(Default)]
struct Slice {
    /// Set, probabilities and means for each kind of plane.
    contexts: Vec<(usize, Probabilities, Vec<Mean>)>,
    /// Position and size in samples, and the planes.
    area: [usize; 4],
    out: Vec<Vec<u16>>,
    ready: bool,
}
enum Source<'a, 'b> {
    Range(&'b mut Range<'a>),
    Golomb(Bits<'a>),
}
mod slice;
/// Whether the picture is coded without knowledge from earlier ones.
pub(crate) fn key(data: &[u8]) -> bool {
    Range::new(data).bit(&mut 128, &Steps::new(&[0; 256]))
}
/// Checksum over a slice together with the sum at its end gives zero.
fn intact(data: &[u8]) -> bool {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            (0..8).fold((i as u32) << 24, |c, _| {
                c << 1 ^ if c >> 31 == 1 { 0x04c1_1db7 } else { 0 }
            })
        })
    });
    let next = |c: u32, &b: &u8| c << 8 ^ table[(c >> 24) as usize ^ b as usize];
    data.iter().fold(0, next) == 0
}
#[derive(Default)]
pub(crate) struct Decoder {
    setup: Option<Setup>,
    global: bool,
    slices: Vec<Slice>,
    /// Planes of the last picture. Lost slices keep what they showed.
    planes: Vec<Vec<u16>>,
}
impl Decoder {
    pub fn new(private: &[u8]) -> Option<Self> {
        let mut d = Self::default();
        if private.len() > 4 {
            d.setup = Some(Setup::read(&mut Range::new(private))?);
            d.global = true
        }
        Some(d)
    }
    pub fn reset(&mut self) {
        self.slices.clear()
    }
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        m.room()?;
        let (w, h) = (m.w, m.h);
        let mut first = Range::new(data);
        let key = first.bit(&mut 128, &Steps::new(&[0; 256]));
        if key && !self.global {
            self.setup = Some(Setup::read(&mut first)?)
        }
        let s = self.setup.as_ref()?;
        let parts = s.parts(data, first)?;
        let sizes = s.prepare(
            &mut self.slices,
            &mut self.planes,
            (key, parts.len()),
            [w, h],
        );
        s.decode(&mut self.slices, parts, key, [w, h]);
        if !self.slices.iter().any(|s| s.ready)
            || !m.recovery && self.slices.iter().any(|s| !s.ready)
        {
            return None;
        }
        for slice in self.slices.iter().filter(|s| s.ready) {
            s.copy(slice, &sizes, &mut self.planes)
        }
        s.display(m, &self.planes)
    }
}
impl Setup {
    fn parts<'a>(&self, data: &'a [u8], first: Range<'a>) -> Option<Vec<Range<'a>>> {
        // The slices tell their sizes at their ends.
        let mut parts: Vec<Range> = vec![];
        if self.version > 2 {
            let tail = if self.checked { 8 } else { 3 };
            let mut end = data.len();
            while end > tail && parts.len() < self.grid[0] * self.grid[1] {
                let b = &data[end - tail..];
                let size = (b[0] as usize) << 16 | (b[1] as usize) << 8 | b[2] as usize;
                let start = end.checked_sub(size + tail)?;
                let part = &data[start..end];
                // An empty slice stands for a damaged one.
                let usable = !self.checked || intact(part);
                let mut r = Range::new(if usable { &part[..size] } else { &[] });
                if start == 0 && usable {
                    r.bit(&mut 128, &Steps::new(&[0; 256]));
                }
                parts.push(r);
                end = start
            }
            parts.reverse()
        } else {
            parts.push(first)
        }
        Some(parts)
    }
    fn prepare(
        &self,
        slices: &mut Vec<Slice>,
        planes: &mut Vec<Vec<u16>>,
        (key, count): (bool, usize),
        [w, h]: [usize; 2],
    ) -> Vec<[usize; 2]> {
        if key || slices.len() != count {
            slices.resize_with(count, Default::default);
            if !key {
                slices.iter_mut().for_each(|s| s.ready = false)
            }
        }
        let sizes: Vec<_> = (0..self.planes()).map(|p| self.size(p, w, h)).collect();
        if planes.len() != sizes.len()
            || planes
                .iter()
                .zip(&sizes)
                .any(|(p, s)| p.len() != s[0] * s[1])
        {
            *planes = sizes.iter().map(|s| vec![0; s[0] * s[1]]).collect()
        }
        sizes
    }

    fn decode(&self, slices: &mut [Slice], parts: Vec<Range>, key: bool, [w, h]: [usize; 2]) {
        let work = |slice: &mut Slice, r: Range| {
            slice.ready = (key || slice.ready)
                && !r.data.is_empty()
                && slice.decode(self, key, [w, h], r).is_some()
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        if parts.len() > 1 && threads > 1 && w * h > 1 << 16 {
            let jobs = std::sync::Mutex::new(slices.iter_mut().zip(parts));
            std::thread::scope(|scope| {
                for _ in 0..threads.min(8) {
                    scope.spawn(|| {
                        loop {
                            let job = jobs.lock().unwrap().next();
                            let Some((slice, r)) = job else { break };
                            work(slice, r)
                        }
                    });
                }
            });
        } else {
            for (slice, r) in slices.iter_mut().zip(parts) {
                work(slice, r)
            }
        }
    }
    fn copy(&self, slice: &Slice, sizes: &[[usize; 2]], planes: &mut [Vec<u16>]) {
        for (p, out) in slice.out.iter().enumerate() {
            let [sw, _] = self.size(p, slice.area[2], slice.area[3]);
            let [mut x, mut y] = [slice.area[0], slice.area[1]];
            if self.chroma && (p == 1 || p == 2) {
                x >>= self.shift[0];
                y >>= self.shift[1]
            }
            let width = sizes[p][0];
            for (i, row) in out.chunks_exact(sw).enumerate() {
                if let Some(to) = planes[p].get_mut((y + i) * width + x..) {
                    let n = sw.min(to.len()).min(width - x);
                    to[..n].copy_from_slice(&row[..n])
                }
            }
        }
    }
    fn display(&self, m: &mut Media, planes: &[Vec<u16>]) -> Option<()> {
        let chroma = layout(self.rgb, self.chroma, self.shift)?;
        let count = if self.chroma { 3 } else { 1 };
        let signal = if self.rgb {
            Signal {
                full: true,
                ..Default::default()
            }
        } else {
            m.signal
        };
        let data = pack(&planes[..count], self.depth);
        m.picture(&data, self.depth, chroma, signal)
    }
}

/// Shared planar sample layouts of FFV1 and HuffYUV pictures.
pub(crate) fn layout(rgb: bool, chroma: bool, shift: [usize; 2]) -> Option<Chroma> {
    let chroma = match (rgb, chroma, shift) {
        (true, ..) => Chroma::Rgb,
        (_, false, _) => Chroma::Mono,
        (.., [0, 0]) => Chroma::C444,
        (.., [0, 1]) => Chroma::C440,
        (.., [1, 0]) => Chroma::C422,
        (.., [1, 1]) => Chroma::C420,
        (.., [2, 0]) => Chroma::C411,
        (.., [2, 2]) => Chroma::C410,
        _ => return None,
    };
    Some(chroma)
}
/// Planes one after another, as bytes or little-endian words.
pub(crate) fn pack(planes: &[Vec<u16>], depth: usize) -> Vec<u8> {
    let all = planes.iter().flatten();
    if depth == 8 {
        all.map(|&v| v as u8).collect()
    } else {
        all.flat_map(|v| v.to_le_bytes()).collect()
    }
}
/// Bits of the rest of a run.
const RUN: [u8; 41] = [
    0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 9, 10, 11, 12, 13,
    14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];
/// Probability after a one, before changes by the stream.
const DEFAULT: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37,
    37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 56, 57, 58, 59,
    60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 75, 76, 77, 78, 79, 80, 81, 82,
    83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103,
    104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 114, 115, 116, 117, 118, 119, 120, 121,
    122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 133, 134, 135, 136, 137, 138, 139,
    140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 152, 153, 154, 155, 156, 157,
    158, 159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 171, 172, 173, 174, 175,
    176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 190, 191, 192, 194,
    194, 195, 196, 197, 198, 199, 200, 201, 202, 202, 204, 205, 206, 207, 208, 209, 209, 210, 211,
    212, 213, 215, 215, 216, 217, 218, 219, 220, 220, 222, 223, 224, 225, 226, 227, 227, 229, 229,
    230, 231, 232, 234, 234, 235, 236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248,
    248, 0, 0, 0, 0, 0, 0, 0,
];

#[cfg(test)]
mod tests;
