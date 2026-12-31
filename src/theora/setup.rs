//! Stream-specific or fixed quantization, color and Huffman tables.
use super::*;

use super::vp3::{AC, BASES, DC, LIMITS, TOKENS};
fn ilog(v: usize) -> usize {
    (usize::BITS - v.leading_zeros()) as usize
}

type Range = (Vec<usize>, Vec<usize>);

fn quantizer_ranges(r: &mut Reader, count: usize) -> Option<Vec<Range>> {
    // Sizes of the ranges and the matrices at their ends.
    let mut ranges: Vec<Range> = vec![];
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

    Some(ranges)
}

fn geometry(first: &[u8]) -> Option<(usize, usize, [usize; 4])> {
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
    Some((cols, rows, [x, rows * 16 - y - h, w, h]))
}
fn colour(first: &[u8]) -> Option<(Chroma, Signal)> {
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
    Some((
        chroma,
        Signal {
            primaries,
            matrix,
            ..Default::default()
        },
    ))
}
fn quantizers(r: &mut Reader, bytes: usize) -> Option<Vec<[u16; 64]>> {
    let mut scales = [[0; 64]; 2];
    for s in &mut scales {
        let n = r.get(4) + 1;
        s.fill_with(|| r.get(n))
    }
    let count = r.get(9) + 1;
    if count > 384 || (r.0.pos >> 3) + count * 64 > bytes {
        return None;
    }
    let bases: Vec<[u8; 64]> = (0..count)
        .map(|_| std::array::from_fn(|_| r.get(8) as u8))
        .collect();

    let ranges = quantizer_ranges(r, count)?;

    Some(matrices(&scales, &bases, &ranges))
}
fn fixed_tree(&(lengths, tokens): &(&[u8; 32], &[u8; 32])) -> Option<Tree> {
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
}
impl Setup {
    pub(super) fn new(private: &[u8]) -> Option<Self> {
        let [first, _, last] = headers(private)?;

        let (cols, rows, window) = geometry(first)?;
        let (chroma, signal) = colour(first)?;
        if !last.starts_with(b"\x82theora") {
            return None;
        }
        let mut r = Reader(Bits::new(&last[7..]));
        let n = r.get(3);
        let limits = std::array::from_fn(|_| r.get(n) as u8);
        let matrices = quantizers(&mut r, last.len())?;
        let trees = (0..80).map(|_| Tree::new(|| r.flag().then(|| r.get(5) as i16)));
        Some(Self {
            old: false,
            cols,
            rows,
            window,
            chroma,
            signal,
            limits,
            trees: trees.collect::<Option<_>>()?,
            matrices,
        })
    }
    /// VP3.1 has fixed tables and no header.
    pub(super) fn vp3(w: usize, h: usize) -> Option<Self> {
        let (cols, rows) = (w.div_ceil(16), h.div_ceil(16));
        if cols * rows == 0 || cols * rows > 1 << 18 {
            return None;
        }
        let ranges: Vec<_> = [0, 1, 1, 2, 2, 2].map(|i| (vec![63], vec![i, i])).into();
        let trees = TOKENS.iter().map(fixed_tree);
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
pub(super) fn matrices(
    scales: &[[usize; 64]; 2],
    bases: &[[u8; 64]],
    ranges: &[Range],
) -> Vec<[u16; 64]> {
    let mut out = vec![];
    for (i, (sizes, ends)) in ranges.iter().enumerate() {
        for (q, (&ac, &dc)) in scales[0].iter().zip(&scales[1]).enumerate() {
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
                let scale = if c == 0 { dc } else { ac };
                (scale * base / 100 * 4).min(4096).max(least) as u16
            }))
        }
    }
    out
}
