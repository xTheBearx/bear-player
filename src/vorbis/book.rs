//! Decode ordered or sparse codewords and expand quantized vector lookups.

use super::{Book, Input, ilog};

fn lengths(b: &mut Input, count: usize) -> Option<Vec<usize>> {
    let mut lengths = Vec::with_capacity(count);
    if b.bit()? {
        let mut length = b.get(5)? + 1;
        while lengths.len() < count {
            if length > 32 {
                return None;
            }
            let n = b.get(ilog(count - lengths.len()))?;
            if lengths.len() + n > count {
                return None;
            }
            lengths.resize(lengths.len() + n, length);
            length += 1;
        }
    } else {
        let sparse = b.bit()?;
        for _ in 0..count {
            lengths.push(if !sparse || b.bit()? {
                1 + b.get(5)?
            } else {
                0
            })
        }
    }
    Some(lengths)
}

fn insert(
    nodes: &mut Vec<[i32; 2]>,
    symbol: usize,
    (code, n): (usize, usize),
    count: usize,
) -> Option<()> {
    let mut at = 0;
    for k in (0..n).rev() {
        let side = (code >> k) & 1;
        if k == 0 {
            nodes[at][side] = -(symbol as i32) - 1
        } else {
            at = child(nodes, at, side, count)?;
        }
    }
    Some(())
}
fn child(nodes: &mut Vec<[i32; 2]>, at: usize, side: usize, count: usize) -> Option<usize> {
    if nodes[at][side] == 0 {
        if nodes.len() > count + 32 {
            return None;
        }
        nodes[at][side] = nodes.len() as i32;
        nodes.push([0; 2])
    }
    Some(nodes[at][side] as usize)
}
fn tree(lengths: Vec<usize>) -> Option<Vec<[i32; 2]>> {
    let count = lengths.len();
    let mut nodes = vec![[0; 2]];
    let mut free = [None; 33];
    free[0] = Some(0usize);
    for (symbol, n) in lengths.into_iter().enumerate() {
        if n == 0 {
            continue;
        }
        let depth = (0..=n).rev().find(|&i| free[i].is_some())?;
        let mut code = free[depth].take()?;
        for next in free.iter_mut().take(n + 1).skip(depth + 1) {
            code *= 2;
            *next = Some(code + 1)
        }
        insert(&mut nodes, symbol, (code, n), count)?;
    }
    Some(nodes)
}

struct Lookup {
    kind: usize,
    minimum: f64,
    step: f64,
    sequence: bool,
    quanta: Vec<usize>,
}
impl Lookup {
    fn read(b: &mut Input, kind: usize, dim: usize, count: usize) -> Option<Self> {
        let min = b.float()?;
        let step = b.float()?;
        let width = 1 + b.get(4)?;
        let seq = b.bit()?;
        let size = if kind == 1 {
            let mut n = 1;
            while (n + 1usize)
                .checked_pow(dim as u32)
                .is_some_and(|x| x <= count)
            {
                n += 1
            }
            n
        } else {
            count * dim
        };
        let q = (0..size)
            .map(|_| b.get(width))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            kind,
            minimum: min,
            step,
            sequence: seq,
            quanta: q,
        })
    }

    fn expand(&self, dim: usize, count: usize) -> Option<Vec<f64>> {
        let mut values = vec![];
        let size = self.quanta.len();
        for i in 0..count {
            let mut idx = i;
            let mut carry = 0.;
            for j in 0..dim {
                let k = if self.kind == 1 {
                    let k = idx % size;
                    idx /= size;
                    k
                } else {
                    i * dim + j
                };
                let x = self.quanta[k] as f64 * self.step + self.minimum + carry;
                if !x.is_finite() {
                    return None;
                }
                values.push(x);
                if self.sequence {
                    carry = x
                }
            }
        }
        Some(values)
    }
}
impl Book {
    pub(super) fn read(b: &mut Input, budget: &mut usize) -> Option<Self> {
        if b.get(24)? != 0x564342 {
            return None;
        }
        let dim = b.get(16)?;
        let count = b.get(24)?;
        if dim == 0 || dim > 4096 || count == 0 || count > 1 << 20 {
            return None;
        }
        *budget = budget.checked_sub(count * 16)?;
        let nodes = tree(lengths(b, count)?)?;
        let values = match b.get(4)? {
            0 => vec![],
            kind @ (1 | 2) => {
                *budget = budget.checked_sub(count * dim * 8)?;
                Lookup::read(b, kind, dim, count)?.expand(dim, count)?
            }
            _ => return None,
        };
        Some(Self { nodes, dim, values })
    }
    pub(super) fn symbol(&self, b: &mut Input) -> Option<usize> {
        let mut node = 0;
        loop {
            let v = self.nodes[node][b.get(1)?];
            if v == 0 {
                return None;
            }
            if v < 0 {
                return Some((-v - 1) as usize);
            }
            node = v as usize;
        }
    }
    pub(super) fn vector(&self, b: &mut Input) -> Option<&[f64]> {
        let start = self.symbol(b)? * self.dim;
        self.values.get(start..start + self.dim)
    }
}
