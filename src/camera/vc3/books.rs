//! VC-3 lookup tables and prefix decoding for runs and coefficients.
use super::*;

/// A prefix code whose words of one length follow each other.
pub(super) struct Book {
    /// Symbol and length for every beginning of eleven bits.
    short: Vec<(u16, u8)>,
    /// End of the words of each length, aligned to 16 bits, and the place of
    /// the first symbol less the first word.
    ends: [u32; 17],
    bases: [i32; 17],
    symbols: Vec<u16>,
}
const SHORT: usize = 11;
impl Book {
    fn new(counts: &[u16], symbols: Vec<u16>) -> Self {
        let mut b = Self {
            short: vec![],
            ends: [0; 17],
            bases: [0; 17],
            symbols,
        };
        let (mut word, mut place) = (0u32, 0);
        for n in 1..=16 {
            word *= 2;
            b.bases[n] = place - word as i32;
            word += counts[n - 1] as u32;
            place += counts[n - 1] as i32;
            b.ends[n] = word << (16 - n)
        }
        b.short = (0..1 << SHORT)
            .map(|i| b.long((i as u64) << (64 - SHORT)))
            .map(|(s, n)| if n as usize > SHORT { (0, 0) } else { (s, n) })
            .collect();
        b
    }
    fn long(&self, word: u64) -> (u16, u8) {
        let top = (word >> 48) as u32;
        for n in 1..=16 {
            if top < self.ends[n] {
                let i = self.bases[n] + (top >> (16 - n)) as i32;
                return (self.symbols[i as usize], n as u8);
            }
        }
        (u16::MAX, 16)
    }
    #[inline(always)]
    pub(super) fn read(&self, word: u64) -> (u16, u32) {
        let (s, n) = self.short[(word >> (64 - SHORT)) as usize];
        if n > 0 {
            return (s, n as u32);
        }
        let (s, n) = self.long(word);
        (s, n as u32)
    }
}
/// The tables of the standard. Weights stand in the order of the scan.
pub(super) struct Tables {
    pub(super) weights: Vec<[u8; 64]>,
    /// Number of bits of a difference between first coefficients.
    pub(super) dc: Vec<Book>,
    /// Level times four, two for a run and one for more bits of the level.
    pub(super) ac: Vec<Book>,
    pub(super) run: Vec<Book>,
}
pub(super) static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut t = Tables {
        weights: vec![],
        dc: vec![],
        ac: vec![],
        run: vec![],
    };
    for line in include_str!("../vc3.txt").lines() {
        let (kind, rest) = line.split_once(' ').unwrap();
        let list = |s: &str| -> Vec<u16> {
            let list = s.split_whitespace();
            list.map(|v| u16::from_str_radix(v, 16).unwrap()).collect()
        };
        let book = || {
            let (counts, symbols) = rest.split_once(':').unwrap();
            Book::new(&list(counts), list(symbols))
        };
        match kind {
            "weight" => {
                let w = list(rest);
                t.weights.push(std::array::from_fn(|i| w[i] as u8))
            }
            "dc" => t.dc.push(book()),
            "ac" => t.ac.push(book()),
            _ => t.run.push(book()),
        }
    }
    t
});
#[test]
fn books_are_complete() {
    let t = &*TABLES;
    assert_eq!((t.weights.len(), t.dc.len()), (20, 2));
    assert_eq!((t.ac.len(), t.run.len()), (6, 4));
    for b in t.ac.iter().chain(&t.run).chain(&t.dc) {
        assert!(b.short.iter().any(|s| s.1 > 0));
        let mut seen = std::collections::HashSet::new();
        for word in 0..1u64 << 16 {
            let (s, n) = b.read(word << 48);
            assert_eq!((s, n), {
                let (s, n) = b.long(word << 48);
                (s, n as u32)
            });
            seen.insert(s);
        }
        seen.remove(&u16::MAX);
        assert_eq!(seen.len(), b.symbols.len());
    }
}
