//! VP6 arithmetic and Huffman coefficient readers and zero-run contexts.
use super::*;

/// A Huffman code as a tree.
#[derive(Clone, Copy, Default)]
pub(super) struct Code {
    /// The two ways from each node: a further one, or 64 and a value.
    next: [[u8; 2]; 12],
    root: u8,
}
impl Code {
    /// Derive a code from the probabilities of a tree.
    pub(super) fn new(model: &[u8], split: &[u8]) -> Self {
        let n = split.len() / 2 + 1;
        let mut weight = [0u32; 24];
        weight[n] = 256;
        let pairs = split.as_chunks::<2>().0.iter().zip(model);
        for (i, (pair, &p)) in pairs.enumerate() {
            let w = weight[n + i];
            weight[pair[0] as usize] = ((w * p as u32) >> 8).max(1);
            weight[pair[1] as usize] = ((w * (255 - p as u32)) >> 8).max(1);
        }
        // Join the two lightest again and again. Of equal ones the joined
        // come first, and then those of a higher value.
        let leaves = (0..n).map(|i| (weight[i], 64 + i as u8));
        let mut nodes: Vec<_> = leaves.collect();
        nodes.sort_by_key(|&(w, v)| (w, u8::MAX - v));
        let mut code = Self::default();
        for i in 0..n - 1 {
            let (a, b) = (nodes[2 * i], nodes[2 * i + 1]);
            code.next[i] = [a.1, b.1];
            let w = a.0 + b.0;
            let start = 2 * i + 2;
            let at = start + nodes[start..].partition_point(|v| v.0 < w);
            nodes.insert(at, (w, i as u8));
        }
        code.root = n as u8 - 2;
        code
    }
    pub(super) fn read(&self, b: &mut Bits) -> Option<usize> {
        let mut at = self.root;
        while at < 64 {
            at = self.next[at as usize][b.flag()? as usize]
        }
        Some(at as usize - 64)
    }
}
pub(super) struct Codes {
    mean: [Code; 2],
    runs: [Code; 2],
    levels: [[[Code; 4]; 3]; 2],
    /// Blocks still to come without a mean, or with nothing but a mean.
    none: [[u32; 2]; 2],
}
impl Codes {
    pub(super) fn new(m: &Models) -> Self {
        let levels = |l: &[[[u8; 11]; 6]; 3]| {
            l.each_ref()
                .map(|l| [0, 1, 2, 3].map(|i| Code::new(&l[i], &SPLIT)))
        };
        Self {
            mean: m.mean.each_ref().map(|p| Code::new(p, &SPLIT)),
            runs: m.runs.each_ref().map(|p| Code::new(p, &SPLIT_RUN)),
            levels: m.levels.each_ref().map(levels),
            none: [[0; 2]; 2],
        }
    }
}
/// The number of further blocks that lack something.
pub(super) fn count(b: &mut Bits) -> Option<u32> {
    Some(match b.get(2)? {
        2 => 2 + b.get(2)?,
        3 => {
            let long = 4 * b.get(1)?;
            6 + long + b.get(2 + long)?
        }
        n => n,
    } as u32)
}

/// A single block in scan order. Only AC values are scaled here.
struct Coefficients<'a> {
    order: &'a Order,
    chroma: usize,
    step: i16,
    out: &'a mut [i16; 64],
}

impl<'a> Coefficients<'a> {
    fn new(order: &'a Order, step: i16, out: &'a mut [i16; 64], i: usize) -> Self {
        Self {
            order,
            step,
            out,
            chroma: i / 4,
        }
    }

    fn store(&mut self, i: usize, v: i16) {
        let value = if i > 0 { v.wrapping_mul(self.step) } else { v };
        self.out[self.order.place[i] as usize] = value;
    }

    /// Read a block and return where it ends.
    fn arithmetic(&mut self, r: &mut Reader, models: &Models, near: usize) -> usize {
        let chroma = self.chroma;
        let mut p = &models.mean[chroma];
        let mut head: &[u8] = &models.near[chroma][near];
        let mut i = 0;
        let mut after = 1;
        while i < 64 {
            let run = if i > 1 && after == 0 || r.bit(head[0]) {
                let (v, context) = level(r, head, p);
                after = context;
                self.store(i, v);
                1
            } else {
                after = 0;
                if i > 0 && !r.bit(head[1]) {
                    break;
                }
                if i == 0 { 1 } else { zero_run(r, models, i) }
            };
            i += run;
            if i < 64 {
                p = &models.levels[chroma][after][GROUP[i] as usize];
                head = p
            }
        }
        i.min(64)
    }

    /// Apply any queued omissions before reading a new token. A run of
    /// missing means and a run of empty AC blocks have distinct counters.
    fn token(
        &self,
        b: &mut Bits,
        code: &Code,
        none: &mut [[u32; 2]; 2],
        i: usize,
    ) -> Option<usize> {
        let plane = self.chroma;
        if i < 2 && none[i][plane] > 0 {
            none[i][plane] -= 1;
            return Some(if i == 0 { 0 } else { 11 });
        }
        let token = code.read(b)?;
        if (i == 0 && token == 0) || (i == 1 && token == 11) {
            none[i][plane] = count(b)?;
        }
        Some(token)
    }

    fn huffman(&mut self, b: &mut Bits, codes: &mut Codes) -> Option<usize> {
        let chroma = self.chroma;
        let mut code = &codes.mean[chroma];
        let mut i = 0;
        while i < 64 {
            let mut run = 1;
            let mut after = 0;
            match self.token(b, code, &mut codes.none, i)? {
                0 if i == 0 => (),
                0 => {
                    run += codes.runs[(i >= 6) as usize].read(b)?;
                    if run >= 9 {
                        run += b.get(6)?
                    }
                }
                11 => break,
                token => {
                    let v = magnitude(b, token)?;
                    after = 1 + (v > 1) as usize;
                    let v = if b.flag()? { -v } else { v };
                    self.store(i, v);
                }
            }
            i += run;
            if i < 64 {
                code = &codes.levels[chroma][after][GROUP[i].min(3) as usize]
            }
        }
        Some(i.min(64))
    }
}

fn magnitude(b: &mut Bits, token: usize) -> Option<i16> {
    let more = match token {
        ..=4 => 0,
        5..=9 => b.get(token - 4)?,
        _ => b.get(11)?,
    };

    Some((BASE[token] + more as i32) as i16)
}

/// Decode the signed value together with the next probability context.
fn level(r: &mut Reader, head: &[u8], p: &[u8]) -> (i16, usize) {
    let (v, after) = if !r.bit(head[2]) {
        (1, 1)
    } else {
        let v = if r.bit(head[3]) {
            let n = r.tree(&SIZE_TREE, &p[6..]);
            let bits = EXTRA[n].iter().enumerate().rev();
            bits.fold(BASE[n + 5], |v, (k, &p)| v + ((r.bit(p) as i32) << k))
        } else if r.bit(head[4]) {
            3 + r.bit(p[5]) as i32
        } else {
            2
        };
        (v, 2)
    };
    let v = if r.flag() { -v } else { v } as i16;
    (v, after)
}

fn zero_run(r: &mut Reader, models: &Models, i: usize) -> usize {
    let p = &models.runs[(i >= 6) as usize];
    let mut run = r.tree(&RUN_TREE, p);
    if run == 0 {
        run = (0..6).fold(9, |v, k| v + ((r.bit(p[8 + k]) as usize) << k))
    }

    run
}

impl Blocks {
    fn huffman(&mut self, b: &mut Bits, codes: &mut Codes, order: &Order, step: i16) -> Option<()> {
        for (i, out) in self.data.iter_mut().enumerate() {
            let mut coeff = Coefficients::new(order, step, out, i);
            self.reach[i] = order.reach[coeff.huffman(b, codes)?];
        }
        Some(())
    }
}

impl Decoder {
    /// Read the coefficients of a macroblock.
    pub(super) fn blocks(
        &mut self,
        p: &mut Parts,
        out: &mut Blocks,
        left: &mut [Edge; 4],
        col: usize,
    ) -> Option<()> {
        let step = p.step[1];
        let (models, order) = (&self.models, &self.order);
        let r = match &mut p.source {
            Source::Huffman(b, codes) => return out.huffman(b, codes, order, step),
            Source::Apart(r) => r,
            Source::Shared => &mut p.r,
        };
        if !r.intact() {
            return None;
        }
        let above = &mut self.above[col];
        for (i, block) in out.data.iter_mut().enumerate() {
            let (a, l) = (&mut above[ABOVE[i]], &mut left[LEFT[i]]);
            let near = a.coded as usize + l.coded as usize;
            let mut coeff = Coefficients::new(order, step, block, i);
            let end = coeff.arithmetic(r, models, near);
            out.reach[i] = order.reach[end];
            a.coded = block[0] != 0;
            l.coded = a.coded
        }
        Some(())
    }
}

#[test]
fn omitted_means_and_tails_consume_independent_runs_without_bits() {
    let order = Order::new(&BANDS, 7);
    let mut block = [0; 64];
    let mut coeff = Coefficients::new(&order, 1, &mut block, 0);
    let mut codes = Codes::new(&Models::default());
    codes.none = [[2, 1], [1, 2]];
    let mut b = Bits::new(&[]);
    assert_eq!(coeff.huffman(&mut b, &mut codes), Some(1));
    assert_eq!(codes.none, [[1, 1], [0, 2]]);
    // The next block omits the mean, but its AC data is missing.
    assert_eq!(coeff.huffman(&mut b, &mut codes), None);
    assert_eq!(codes.none, [[0, 1], [0, 2]]);
    assert_eq!(b.pos, 0);
}
