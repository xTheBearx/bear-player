//! Formats of cameras and editing systems. Every picture stands alone and
//! consists of parts that can be decoded side by side.
mod dct;
pub(crate) mod dv;
pub(crate) mod prores;
pub(crate) mod vc3;
use crate::{
    Media,
    color::{Chroma, Signal},
    demux::Codec,
};
use std::{ops::Range, sync::Mutex};

/// Recognise a picture by its first bytes.
pub(crate) fn guess(b: &[u8]) -> Option<Codec> {
    if dv::begins(b) && dv::system(b, None).is_some() {
        Some(Codec::Dv)
    } else if vc3::header(b).is_some() {
        Some(Codec::Dnx)
    } else {
        // Matroska leaves no more than the length of the header to see.
        let sure = b.get(4..8) == Some(b"icpf")
            || b.first() == Some(&0) && matches!(b.get(1), Some(20 | 84 | 148));
        let f = prores::header(b).filter(|f| sure && f.w > 0 && f.h > 0)?;
        (f.w <= 16384).then_some(Codec::Prores)
    }
}
/// Hand over a picture. The first one sets the size of the video.
fn show(
    m: &mut Media,
    data: &[u8],
    (depth, chroma, signal): (usize, Chroma, Signal),
    size: (usize, usize),
) -> Option<()> {
    if m.w == 0 {
        (m.w, m.h) = size
    }
    m.picture_sized(data.into(), (depth, chroma), signal, size)
}

/// Threads worth starting for a picture with this many samples.
fn crew(samples: usize) -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    if samples < 1 << 18 {
        return 1;
    }
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(8)))
}
/// Work on every item, on several threads if asked for. Each thread keeps a
/// state of its own.
fn each<T: Send, S>(
    items: Vec<T>,
    threads: usize,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, T) + Sync,
) {
    let threads = threads.min(items.len());
    if threads < 2 {
        let mut s = state();
        return items.into_iter().for_each(|i| work(&mut s, i));
    }
    let queue = Mutex::new(items.into_iter());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut s = state();
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.next());
                    let Some(item) = next else { break };
                    work(&mut s, item)
                }
            });
        }
    })
}
/// Bits of a byte string. Zeros follow its end.
#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    /// The next bits from the top of a word, of which 57 are valid.
    #[inline(always)]
    fn window(&self) -> u64 {
        let at = self.pos / 8;
        let word = match self.data.get(at..at + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => self.tail(at),
        };
        word << (self.pos % 8)
    }
    #[cold]
    fn tail(&self, at: usize) -> u64 {
        let rest = self.data.get(at..).unwrap_or_default();
        let mut b = [0; 8];
        b[..rest.len()].copy_from_slice(rest);
        u64::from_be_bytes(b)
    }
    fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.pos)
    }
}
/// The size of a picture whose planes all have every line.
#[derive(Clone, Copy, PartialEq, Default)]
struct Shape {
    w: usize,
    h: usize,
    /// Full width of the colour planes instead of half.
    full: bool,
    /// Bytes of a sample.
    bytes: usize,
}
impl Shape {
    fn widths(self) -> [usize; 3] {
        let c = if self.full {
            self.w
        } else {
            self.w.div_ceil(2)
        };
        [self.w, c, c]
    }
    fn len(self) -> usize {
        self.widths().iter().sum::<usize>() * self.h * self.bytes
    }
    fn valid(self) -> Option<Self> {
        (self.w > 0 && self.h > 0 && self.w * self.h <= 1 << 26).then_some(self)
    }
    /// Cut a picture into strips with the same lines of all planes.
    fn strips(self, out: &mut [u8], lines: usize) -> Vec<Strip<'_>> {
        let [a, b, c] = self.widths().map(|w| w * self.bytes);
        let (y, rest) = out.split_at_mut(a * self.h);
        let (u, v) = rest.split_at_mut(b * self.h);
        let u = u.chunks_mut(b * lines);
        let v = v.chunks_mut(c * lines);
        let planes = y.chunks_mut(a * lines).zip(u).zip(v);
        planes
            .enumerate()
            .map(|(row, ((y, u), v))| Strip {
                row,
                shape: self,
                planes: [y, u, v],
            })
            .collect()
    }
}
struct Strip<'a> {
    /// Number of the strip from the top.
    row: usize,
    shape: Shape,
    planes: [&'a mut [u8]; 3],
}
impl Strip<'_> {
    fn line(bytes: usize, line: &mut [u8], source: &[u16]) {
        if bytes == 1 {
            for (o, &v) in line.iter_mut().zip(source) {
                *o = v as u8
            }
        } else {
            for (o, &v) in line.as_chunks_mut::<2>().0.iter_mut().zip(source) {
                *o = v.to_le_bytes()
            }
        }
    }
    /// Copy some columns of a band, from line `first` on every `step` lines.
    fn put(&mut self, band: &Band, x: Range<usize>, first: usize, step: usize) {
        let widths = self.shape.widths();
        let bytes = self.shape.bytes;
        for (c, plane) in self.planes.iter_mut().enumerate() {
            let share = if c > 0 && !self.shape.full { 2 } else { 1 };
            let from = (x.start / share).min(widths[c]);
            let to = x.end.div_ceil(share).min(widths[c]);
            let lines = plane.chunks_mut(widths[c] * bytes).skip(first);
            let source = band.planes[c].chunks(band.stride(c));
            for (line, source) in lines.step_by(step).zip(source) {
                let (line, source) = (&mut line[from * bytes..to * bytes], &source[from..to]);
                Self::line(bytes, line, source);
            }
        }
    }
}
/// Sixteen lines of whole macroblocks.
struct Band {
    planes: [Vec<u16>; 3],
}
impl Band {
    fn new(columns: usize, full: bool) -> Self {
        let colour = vec![0; columns * if full { 256 } else { 128 }];
        Self {
            planes: [vec![0; columns * 256], colour.clone(), colour],
        }
    }
    fn stride(&self, plane: usize) -> usize {
        self.planes[plane].len() / 16
    }
}
#[test]
fn work_is_shared() {
    let sum = std::sync::atomic::AtomicUsize::new(0);
    for threads in [1, 3] {
        each(
            (0..100).collect(),
            threads,
            || (),
            |_, i: usize| {
                sum.fetch_add(i, std::sync::atomic::Ordering::Relaxed);
            },
        );
    }
    assert_eq!(sum.into_inner(), 2 * 4950);
}
#[test]
fn strips_cover_odd_sizes() {
    let shape = Shape {
        w: 19,
        h: 35,
        full: false,
        bytes: 1,
    };
    let mut out = vec![0; shape.len()];
    let mut band = Band::new(2, false);
    band.planes.iter_mut().for_each(|p| p.fill(7));
    for mut s in shape.strips(&mut out, 32) {
        s.put(&band, 0..16, 0, 2);
        s.put(&band, 16..32, 0, 2);
        s.put(&band, 0..32, 1, 2);
    }
    assert_eq!(out, vec![7; shape.len()]);
}
