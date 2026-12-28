// AV1 5.11. Palette caches are reset at each 64-pixel row.
use super::{Symbols, tables::*};
#[derive(Clone)]
pub(super) struct Palette {
    y: [[[usize; 3]; 3]; 7],
    uv: [[usize; 3]; 2],
    size: [[[usize; 8]; 7]; 2],
    colors: [[[usize; 9]; 5]; 14],
}
impl Default for Palette {
    fn default() -> Self {
        Self {
            y: PAL_Y,
            uv: [32461, 21488].map(|v| [v, 32768, 0]),
            size: [Y_SIZE, UV_SIZE],
            colors: COLORS,
        }
    }
}
fn literal(s: &mut Symbols, n: usize) -> Option<usize> {
    let mut v = 0;
    for _ in 0..n {
        v = v * 2 + s.read(&mut [16384, 32768, 0])?
    }
    Some(v)
}
fn values(s: &mut Symbols, n: usize, cache: &[u16], luma: bool, depth: usize) -> Option<Vec<u16>> {
    let mut v = Vec::new();
    for &c in cache {
        if v.len() == n {
            break;
        }
        if literal(s, 1)? != 0 {
            v.push(c)
        }
    }
    if v.len() < n {
        v.push(literal(s, depth)? as u16)
    }
    if v.len() < n {
        let mut bits = depth - 3 + literal(s, 2)?;
        while v.len() < n {
            let x = (*v.last()? as usize + literal(s, bits)? + luma as usize).min((1 << depth) - 1);
            v.push(x as u16);
            let range = (1 << depth) - x - luma as usize;
            bits =
                bits.min(usize::BITS as usize - range.saturating_sub(1).leading_zeros() as usize);
        }
    }
    v.sort_unstable();
    Some(v)
}
impl Palette {
    pub fn reset(&mut self) {
        for a in self.y.iter_mut().flatten().chain(self.uv.iter_mut()) {
            a[2] = 0
        }
        for a in self.size.iter_mut().flatten() {
            a[7] = 0
        }
        for (i, rows) in self.colors.iter_mut().enumerate() {
            for a in rows {
                a[i % 7 + 2] = 0
            }
        }
    }
    fn map(
        &mut self,
        s: &mut Symbols,
        n: usize,
        p: usize,
        w: usize,
        h: usize,
    ) -> Option<Vec<usize>> {
        let (w, h) = ((w >> p).max(4), (h >> p).max(4));
        let mut map = vec![0usize; w * h];
        let bits = n.ilog2() as usize;
        let cap = (2 << bits) - n;
        let first = literal(s, bits)?;
        map[0] = if first < cap {
            first
        } else {
            2 * first - cap + literal(s, 1)?
        };
        for d in 1..w + h - 1 {
            for x in (d.saturating_sub(h - 1)..=d.min(w - 1)).rev() {
                let y = d - x;
                let k = y * w + x;
                let mut scores = [0; 8];
                if x > 0 {
                    scores[map[k - 1]] += 2
                }
                if y > 0 {
                    scores[map[k - w]] += 2
                }
                if x > 0 && y > 0 {
                    scores[map[k - w - 1]] += 1
                }
                let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
                order[..n].sort_by_key(|&v| std::cmp::Reverse(scores[v]));
                let ctx = match scores[order[0]] + 2 * (scores[order[1]] + scores[order[2]]) {
                    2 => 0,
                    5 => 4,
                    6 => 3,
                    7 => 2,
                    8 => 1,
                    _ => return None,
                };
                map[k] = order[s.read(&mut self.colors[7 * p + n - 2][ctx][..=n])?];
            }
        }
        Some(map)
    }
    pub fn cache(
        top: &super::partition::Context,
        left: &super::partition::Context,
        y: usize,
    ) -> (usize, [Vec<u16>; 2]) {
        let ctx =
            usize::from(!top.palette[0].is_empty()) + usize::from(!left.palette[0].is_empty());
        let mut cache = left.palette.clone();
        if y % 64 != 0 {
            for p in 0..2 {
                cache[p].extend_from_slice(&top.palette[p]);
                cache[p].sort_unstable();
                cache[p].dedup();
            }
        }
        (ctx, cache)
    }
    pub fn read(
        &mut self,
        s: &mut Symbols,
        w: usize,
        h: usize,
        ctx: usize,
        left: &mut [Vec<u16>; 2],
        uv: bool,
        y: bool,
        depth: usize,
    ) -> Option<[Vec<u16>; 3]> {
        let mut list: [Vec<u16>; 3] = Default::default();
        let sz = (w * h).ilog2() as usize - 6;
        if y && s.read(&mut self.y[sz][ctx])? != 0 {
            let n = 2 + s.read(&mut self.size[0][sz])?;
            list[0] = values(s, n, &left[0], true, depth)?;
        }
        let above = !list[0].is_empty();
        if uv && s.read(&mut self.uv[above as usize])? != 0 {
            let n = 2 + s.read(&mut self.size[1][sz])?;
            list[1] = values(s, n, &left[1], false, depth)?;
            if literal(s, 1)? == 0 {
                for _ in 0..n {
                    list[2].push(literal(s, depth)? as u16)
                }
            } else {
                let bits = depth - 4 + literal(s, 2)?;
                let mut v = literal(s, depth)? as u16;
                list[2].push(v);
                for _ in 1..n {
                    let delta = literal(s, bits)? as u16;
                    v = if delta != 0 && literal(s, 1)? != 0 {
                        v.wrapping_sub(delta)
                    } else {
                        v.wrapping_add(delta)
                    };
                    v &= (1 << depth) - 1;
                    list[2].push(v);
                }
            }
        }
        Some(list)
    }
    pub fn tokens(
        &mut self,
        s: &mut Symbols,
        w: usize,
        h: usize,
        left: &mut [Vec<u16>; 2],
        list: [Vec<u16>; 3],
    ) -> Option<[Vec<u16>; 3]> {
        let mut out: [Vec<u16>; 3] = Default::default();
        for p in 0..2 {
            left[p].clone_from(&list[p]);
            left[p].dedup();
            if !list[p].is_empty() {
                let ids = self.map(s, list[p].len(), p, w, h)?;
                for c in p..=2 * p {
                    out[c] = ids.iter().map(|&i| list[c][i]).collect()
                }
            }
        }
        Some(out)
    }
}
