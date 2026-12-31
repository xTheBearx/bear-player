//! Positioned reads and detection of missing data in partly downloaded files.
use super::{Range, index, pcm};
use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

pub(crate) trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}
/// Positioned reads through a small window. The window grows while reads are
/// sequential, so that hopping between headers stays cheap.
pub(crate) struct Input {
    source: Box<dyn Source>,
    pub len: u64,
    window: Vec<u8>,
    start: u64,
    /// How much to read at once while going through a file.
    step: usize,
    /// Leave half of the time to others who read from the same disk. This is
    /// how much is owed to them.
    gentle: Option<Duration>,
}
impl Input {
    pub fn new(mut source: Box<dyn Source>) -> Option<Self> {
        let len = source.seek(SeekFrom::End(0)).ok()?;
        Some(Self {
            source,
            len,
            window: vec![],
            start: 0,
            step: 65536,
            gentle: None,
        })
    }
    /// Read in long stretches, as most of it is needed anyway.
    pub fn read_ahead(&mut self) {
        self.step = 1 << 20
    }
    /// How much to read at once while going through the file.
    pub fn stride(&mut self, n: usize) {
        self.step = n
    }
    pub fn be_gentle(&mut self) {
        self.read_ahead();
        self.gentle = Some(Duration::ZERO)
    }
    /// Sound that a WAVE file holds for a digital output.
    pub fn hidden(&mut self) -> Option<pcm::Hidden> {
        pcm::Hidden::open(&mut self.source)
    }
    fn load(&mut self, pos: u64, n: usize) -> Option<()> {
        let started = Instant::now();
        self.fetch(pos, n)?;
        if let Some(owed) = &mut self.gentle {
            *owed += started.elapsed();
            // Sleeping takes several milliseconds at least on some systems.
            if *owed > Duration::from_millis(30) {
                std::thread::sleep(std::mem::take(owed).min(Duration::from_secs(1)))
            }
        }
        Some(())
    }
    fn fetch(&mut self, pos: u64, n: usize) -> Option<()> {
        self.source.seek(SeekFrom::Start(pos)).ok()?;
        self.window.resize(n, 0);
        self.start = pos;
        let mut done = 0;
        while done < n {
            match self.source.read(&mut self.window[done..]) {
                Ok(0) => break,
                Ok(k) => done += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
                Err(_) => {
                    self.window.clear();
                    return None;
                }
            }
        }
        self.window.truncate(done);
        Some(())
    }
    /// Up to `n` bytes, fewer only at the end of the file.
    pub fn peek(&mut self, pos: u64, n: usize) -> &[u8] {
        let n = n.min(self.len.saturating_sub(pos) as usize);
        let end = self.start + self.window.len() as u64;
        if pos < self.start || pos + n as u64 > end {
            let next = pos >= self.start && pos <= end + self.step as u64;
            let size = n.max(if next { self.step } else { 4096 });
            let size = size.min(self.len.saturating_sub(pos) as usize);
            if self.load(pos, size).is_none() {
                return &[];
            }
        }
        let at = (pos - self.start) as usize;
        let window = self.window.get(at..).unwrap_or_default();
        &window[..n.min(window.len())]
    }
    pub fn get(&mut self, pos: u64, n: usize) -> Option<&[u8]> {
        if n > 256 << 20 {
            return None;
        }
        Some(self.peek(pos, n)).filter(|b| b.len() == n)
    }
    /// First position from `pos` on where `test` accepts the bytes there. It
    /// sees at least `width` bytes except near the end of the file.
    pub fn find(
        &mut self,
        mut pos: u64,
        end: u64,
        width: usize,
        test: impl Fn(&[u8]) -> bool,
    ) -> Option<u64> {
        while pos < end {
            index::active()?;
            let block = self.peek(pos, 1 << 16);
            if block.is_empty() {
                return None;
            }
            let last = block.len() < 1 << 16;
            let n = block.len() - if last { 0 } else { width };
            if block.iter().all(|&b| b == 0) {
                pos += n as u64;
                continue;
            }
            if let Some(i) = (0..n).find(|&i| test(&block[i..])) {
                return Some(pos + i as u64).filter(|&p| p < end);
            }
            if last {
                return None;
            }
            pos += n as u64
        }
        None
    }
}

/// Parts of a file that hold no data: beyond its end, holes in a sparse file
/// or blocks of zeros left by a download program.
#[derive(Default, Clone, Debug)]
pub(crate) struct Holes(pub(super) Vec<Range<u64>>);
impl Holes {
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn ranges(&self) -> &[Range<u64>] {
        &self.0
    }
    pub fn add(&mut self, r: Range<u64>) {
        if r.start >= r.end {
            return;
        }
        self.0.push(r);
        self.0.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<u64>> = vec![];
        for r in self.0.drain(..) {
            match merged.last_mut() {
                Some(p) if r.start <= p.end => p.end = p.end.max(r.end),
                _ => merged.push(r),
            }
        }
        self.0 = merged
    }
    pub fn hit(&self, r: Range<u64>) -> bool {
        let i = self.0.partition_point(|h| h.end <= r.start);
        self.0.get(i).is_some_and(|h| h.start < r.end)
    }
    /// Sample a file for empty blocks. Few reads settle that a file is whole.
    /// Otherwise the borders of every gap are found by bisection.
    pub fn scan(input: &mut Input, suspect: bool) -> Option<Self> {
        let blocks = input.len / BLOCK;
        if blocks < 2 {
            return Some(Self::default());
        }
        let mut found = suspect;
        if !found {
            for p in places(blocks, 24) {
                found |= empty(input, p)?;
            }
        }
        if !found {
            return Some(Self::default());
        }
        let points = places(blocks, 2048);
        let state = points
            .iter()
            .map(|&p| empty(input, p))
            .collect::<Option<Vec<_>>>()?;
        let (mut holes, start) = Self::boundaries(input, &points, &state)?;
        if let Some(s) = start {
            holes.0.push(s..Self::end(input, blocks))
        }
        // A short run of zeros is ordinary padding.
        holes.0.retain(|h| h.end - h.start >= 4 * BLOCK);
        Some(holes)
    }

    fn end(input: &mut Input, blocks: u64) -> u64 {
        // The last bytes do not fill a block.
        let tail = blocks * BLOCK;
        let n = (input.len - tail) as usize;
        let rest = input
            .get(tail, n)
            .is_some_and(|b| b.iter().any(|&v| v != 0));

        if rest { tail } else { input.len }
    }

    fn boundaries(
        input: &mut Input,
        points: &[u64],
        state: &[bool],
    ) -> Option<(Self, Option<u64>)> {
        let mut holes = Self::default();
        let mut start = state[0].then_some(0);
        for i in 1..points.len() {
            if state[i] == state[i - 1] {
                continue;
            }
            let (mut a, mut b) = (points[i - 1], points[i]);
            while b - a > 1 {
                let mid = a + (b - a) / 2;
                if empty(input, mid)? == state[i - 1] {
                    a = mid
                } else {
                    b = mid
                }
            }
            if state[i] {
                start = Some(b * BLOCK)
            } else if let Some(s) = start.take() {
                holes.0.push(s..b * BLOCK)
            }
        }

        Some((holes, start))
    }
}
const BLOCK: u64 = 4096;
fn empty(input: &mut Input, b: u64) -> Option<bool> {
    index::active()?;
    Some(
        input
            .get(b * BLOCK, BLOCK as usize)
            .is_none_or(|b| b.iter().all(|&v| v == 0)),
    )
}
fn places(blocks: u64, n: u64) -> Vec<u64> {
    let n = n.min(blocks);
    let mut v: Vec<u64> = (0..n).map(|i| i * (blocks - 1) / (n - 1).max(1)).collect();
    v.dedup();
    v
}
#[test]
fn holes_are_found_exactly() {
    let mut data = vec![7u8; 1 << 20];
    data[100 * 4096..180 * 4096].fill(0);
    data[250 * 4096..].fill(0);
    data[9000..9100].fill(0);
    let mut input = Input::new(Box::new(std::io::Cursor::new(data.clone()))).unwrap();
    let holes = Holes::scan(&mut input, false).unwrap();
    assert_eq!(
        holes.ranges(),
        [100 * 4096..180 * 4096, 250 * 4096..256 * 4096]
    );
    assert!(holes.hit(180 * 4096 - 1..180 * 4096 + 5));
    assert!(!holes.hit(180 * 4096..250 * 4096));
    let mut input = Input::new(Box::new(std::io::Cursor::new(vec![1u8; 1 << 20]))).unwrap();
    assert!(!Holes::scan(&mut input, true).unwrap().any());
    let found = input.find(5, 1 << 20, 4, |b| b.starts_with(&[1, 1]));
    assert_eq!(found, Some(5));
}
