//! AV1 7.10.2. Paired candidates share a weight and an insertion order.
use super::{
    motion::{Field, Global},
    partition::Block,
};
type Mv = [i32; 2];
type Pair = [Mv; 2];
pub(super) fn candidates(
    b: Block,
    width: usize,
    height: usize,
    refs: [usize; 2],
    field: &Field,
    gm: &[Global; 7],
    precision: usize,
    grid: &[u8],
    sizes: &[[u8; 2]],
    primary: &[(Mv, bool)],
    secondary: &[Mv],
    global: &[bool],
) -> (Vec<(Pair, usize)>, usize) {
    let stride = width / 4;
    let (cx, cy, w, h) = (b.x / 4, b.y / 4, b.w / 4, b.h / 4);
    let mask = (1 << refs[0]) | (1 << refs[1]);
    let mut stack: Vec<(Pair, usize)> = Vec::with_capacity(8);
    let mut add = |p: Pair, n: usize, near: bool| {
        if let Some(c) = stack.iter_mut().find(|c| c.0 == p) {
            c.1 += n
        } else if stack.len() < 8 {
            stack.push((p, n + if near { 1024 } else { 0 }));
        }
    };
    let at = |x: usize, y: usize| {
        if x < stride && y < height / 4 {
            Some(y * stride + x)
        } else {
            None
        }
    };
    let neighbor = |k: usize| {
        let mut pair = [primary[k].0, secondary[k]];
        if global[k] {
            for (i, r) in refs.iter().copied().enumerate() {
                if gm[r].affine {
                    pair[i] = gm[r].vector(b, precision);
                }
            }
        }
        pair
    };
    let mut sides = [false; 2];
    let mut near = 0;
    let mut new = false;
    for d in [1, 3, 5] {
        for axis in 0..2 {
            let (a, t, n) = if axis == 0 { (cx, cy, w) } else { (cy, cx, h) };
            let (a, t) = if d == 1 {
                (a, t.wrapping_sub(1))
            } else {
                (a | 1, (t + (t & 1)).wrapping_sub(d))
            };
            let mut i = 0;
            while i < n.min(16) {
                let Some(k) = (if axis == 0 {
                    at(a + i, t)
                } else {
                    at(t, a + i)
                }) else {
                    break;
                };
                let len = n.min(sizes[k][axis] as usize).max(if n >= 16 {
                    4
                } else if d > 1 {
                    2
                } else {
                    1
                });
                if grid[k] == mask {
                    sides[axis] = true;
                    new |= d == 1 && primary[k].1;
                    add(neighbor(k), len * 2, d == 1);
                }
                i += len;
            }
        }
        if d == 1 {
            if w.max(h) <= 16
                && let Some(k) = at(cx + w, cy.wrapping_sub(1))
                && grid[k] == mask
            {
                sides[0] = true;
                new |= primary[k].1;
                add(neighbor(k), 4, true);
            }
            near = sides[0] as usize + sides[1] as usize;
            if field.enabled {
                let mut sample = |x, y| {
                    if let [Some(a), Some(c)] = refs.map(|r| field.lookup(x, y, r, precision)) {
                        add([a, c], 2, false);
                    }
                };
                for j in (0..h.min(16)).step_by(if h >= 16 { 4 } else { 2 }) {
                    for i in (0..w.min(16)).step_by(if w >= 16 { 4 } else { 2 }) {
                        sample(cx + i, cy + j);
                    }
                }
                if w.max(h) < 16 {
                    for (i, j) in [
                        (cx.wrapping_sub(2), cy + h),
                        (cx + w, cy + h),
                        (cx + w, cy + h - 2),
                    ] {
                        if i / 16 == cx / 16 && j / 16 == cy / 16 {
                            sample(i, j)
                        }
                    }
                }
            }
            if let Some(k) = at(cx.wrapping_sub(1), cy.wrapping_sub(1))
                && grid[k] == mask
            {
                sides[0] = true;
                add(neighbor(k), 4, false);
            }
        }
    }
    stack.sort_by_key(|v| std::cmp::Reverse(v.1));
    if stack.len() < 2 {
        let mut same: [Vec<Mv>; 2] = Default::default();
        let mut other: [Vec<Mv>; 2] = Default::default();
        let len = w.min(h).min(16).min(stride - cx).min(height / 4 - cy);
        for axis in 0..2 {
            let mut i = 0;
            while i < len {
                let Some(k) = (if axis == 0 {
                    at(cx + i, cy.wrapping_sub(1))
                } else {
                    at(cx.wrapping_sub(1), cy + i)
                }) else {
                    break;
                };
                let mut bits = grid[k];
                for v in [primary[k].0, secondary[k]] {
                    if bits == 0 {
                        break;
                    }
                    let r = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    for l in 0..2 {
                        if r == refs[l] {
                            if same[l].len() < 2 {
                                same[l].push(v);
                            }
                        } else {
                            if other[l].len() < 2 {
                                other[l].push(
                                    if (field.distance[r] < 0) != (field.distance[refs[l]] < 0) {
                                        v.map(|a| -a)
                                    } else {
                                        v
                                    },
                                );
                            }
                        }
                    }
                }
                i += sizes[k][axis] as usize;
            }
        }
        let mut filled = [[[0; 2]; 2]; 2];
        for l in 0..2 {
            for j in 0..2 {
                filled[j][l] = same[l]
                    .iter()
                    .chain(&other[l])
                    .nth(j)
                    .copied()
                    .unwrap_or_else(|| gm[refs[l]].vector(b, precision));
            }
        }
        if stack.is_empty() {
            stack.extend(filled.map(|v| (v, 2)));
        } else {
            stack.push((filled[usize::from(filled[0] == stack[0].0)], 2));
        }
    }
    for mv in stack.iter_mut().flat_map(|v| v.0.iter_mut()) {
        super::motion::clamp_candidate(mv, b, width, height);
    }
    let total = sides[0] as usize + sides[1] as usize;
    let r = [total, 2 + total, 5][near] >> 1;
    let n = [total.min(1), 3 - new as usize, 5 - new as usize][near].min(4);
    (
        stack,
        [[0, 1, 1, 1, 1], [1, 2, 3, 4, 4], [4, 4, 5, 6, 7]][r][n],
    )
}
