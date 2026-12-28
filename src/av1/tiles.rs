// AV1 sections 5.9 and 5.11. Each independently coded tile has fresh
// probability and neighbor state. Tile payload lengths are little endian.
use super::{Bits, Sequence, intra};
pub(super) struct Tiles {
    x: Vec<usize>,
    y: Vec<usize>,
    bits: usize,
    length: usize,
    context: usize,
}
fn log(n: usize) -> usize {
    n.next_power_of_two().ilog2() as usize
}
fn uniform(b: &mut Bits, size: usize) -> Option<(Vec<usize>, usize)> {
    let mut shift = 0;
    while shift < log(size) && b.flag()? {
        shift += 1
    }
    let stride = size.div_ceil(1 << shift);
    let mut v: Vec<_> = (0..size).step_by(stride).collect();
    v.push(size);
    Some((v, shift))
}
fn explicit(b: &mut Bits, size: usize, limit: usize) -> Option<Vec<usize>> {
    let mut v = vec![0];
    let mut i = 0;
    while i < size {
        let n = limit.min(size - i);
        let bits = n.ilog2() as usize;
        let cut = (2 << bits) - n;
        let val = b.get(bits)?;
        i += 1 + if val < cut {
            val
        } else {
            2 * val - cut + b.get(1)?
        };
        v.push(i);
    }
    Some(v)
}
impl Tiles {
    pub fn single(&self) -> bool {
        self.x.len() == 2 && self.y.len() == 2
    }
    pub fn parse(b: &mut Bits, seq: &Sequence) -> Option<Self> {
        let sb = seq.sb;
        let cols = seq.width.div_ceil(sb);
        let rows = seq.height.div_ceil(sb);
        let (mut x, mut y, bits) = if b.flag()? {
            let (x, c) = uniform(b, cols)?;
            let (y, r) = uniform(b, rows)?;
            (x, y, c + r)
        } else {
            let x = explicit(b, cols, cols)?;
            let widest = x.windows(2).map(|v| v[1] - v[0]).max()?;
            let y = explicit(b, rows, cols * rows / widest)?;
            let bits = log(x.len() - 1) + log(y.len() - 1);
            (x, y, bits)
        };
        let count = (x.len() - 1) * (y.len() - 1);
        if count > 512 {
            return None;
        }
        let context = b.get(bits)?;
        if context >= count {
            return None;
        }
        let length = if bits == 0 { 0 } else { b.get(2)? + 1 };
        for i in &mut x {
            *i = (*i * sb).min(seq.width)
        }
        for i in &mut y {
            *i = (*i * sb).min(seq.height)
        }
        Some(Self {
            x,
            y,
            bits,
            length,
            context,
        })
    }
    pub fn decode(
        &self,
        seq: &Sequence,
        groups: &[&[u8]],
        update: bool,
        screen: bool,
        intrabc: bool,
        mut model: Option<&mut super::inter::Model>,
        q: super::quant::Indices,
        select: bool,
        reduced_tx: bool,
        filters: super::filters::Filters,
    ) -> Option<Vec<u16>> {
        let count = (self.x.len() - 1) * (self.y.len() - 1);
        if count > 1 && filters.active() {
            return None;
        }
        let mut decode = |d: &[u8], w, h, id| {
            if q.lossy() {
                return super::quant::tile(
                    d,
                    update,
                    w,
                    h,
                    seq.sb,
                    seq.depth,
                    q,
                    select,
                    reduced_tx,
                    screen,
                    seq.filter,
                    seq.edge,
                    filters,
                    if id == self.context {
                        model.take()
                    } else {
                        None
                    },
                );
            }
            intra::tile(
                d,
                update,
                w,
                h,
                screen,
                intrabc,
                seq.filter,
                seq.edge,
                seq.sb,
                seq.depth,
                if id == self.context {
                    model.take()
                } else {
                    None
                },
            )
        };
        if groups.is_empty() || groups.len() > count {
            return None;
        }
        if count == 1 {
            return decode(groups[0], seq.width, seq.height, 0);
        }
        let pixels = seq.width * seq.height;
        let mut out = vec![0; pixels * 3 / 2];
        let mut index = 0;
        let cols = self.x.len() - 1;
        for &group in groups {
            let mut bits = Bits::new(group);
            let (start, end) = if bits.flag()? {
                (bits.get(self.bits)?, bits.get(self.bits)?)
            } else {
                (0, count - 1)
            };
            if start != index
                || end < start
                || end >= count
                || bits.get((8 - bits.pos % 8) % 8)? != 0
            {
                return None;
            }
            let mut data = group.get(bits.pos / 8..)?;
            while index <= end {
                let row = &self.y[index / cols..];
                let col = &self.x[index % cols..];
                let n = if index == end {
                    data.len()
                } else {
                    let (len, tail) = data.split_at_checked(self.length)?;
                    data = tail;
                    len.iter()
                        .rev()
                        .fold(0usize, |v, &b| v * 256 + b as usize)
                        .checked_add(1)?
                };
                index += 1;
                let (payload, tail) = data.split_at_checked(n)?;
                data = tail;
                let (w, h) = (col[1] - col[0], row[1] - row[0]);
                let tile = decode(payload, w, h, index - 1)?;
                let mut src = 0;
                for (start, p) in [(0, 0), (pixels, 1), (pixels + pixels / 4, 1)] {
                    for y in row[0] >> p..row[1] >> p {
                        let dst = start + y * (seq.width >> p) + (col[0] >> p);
                        out[dst..dst + (w >> p)].copy_from_slice(&tile[src..src + (w >> p)]);
                        src += w >> p;
                    }
                }
            }
        }
        (index == count).then_some(out)
    }
}
