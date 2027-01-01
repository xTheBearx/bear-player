//! Gather same-reference and alternate motion vectors in VP9 search order.
use super::*;
impl Tile<'_, '_> {
    /// Vectors of nearby blocks, and the context for the mode (section 6.5).
    pub(super) fn candidates(
        &self,
        m: &Mi,
        r: u8,
        [row, col]: [usize; 2],
        sub: Option<usize>,
    ) -> ([Mv; 2], usize) {
        let h = self.h;
        let mut list = List::default();
        let places = SEARCH[m.size as usize].as_chunks::<2>().0;
        let place = |[y, x]: [i8; 2]| {
            let (y, x) = (row as isize + y as isize, col as isize + x as isize);
            let inside =
                y >= 0 && y < h.rows as isize && x >= self.start as isize && x < self.end as isize;
            inside.then(|| &self.mi[y as usize * h.cols + x as usize])
        };

        let ctx = list.primary(r, &places[..2], sub, place);
        let old = self.old_mi.get(row * h.cols + col);

        let same = places[2..].iter().copied().filter_map(place).chain(old);
        list.extend(same, |list, n| list.same(n, r, 3));
        let others = places.iter().copied().filter_map(place).chain(old);
        list.extend(others, |list, n| list.different(n, r, h));
        (list.clamped([row, col], m, h), ctx)
    }
    /// Nearest and near vectors of a 4x4 block.
    pub(super) fn small_candidates(&self, m: &Mi, i: usize, at: [usize; 2], b: usize) -> [Mv; 2] {
        let (list, _) = self.candidates(m, m.refs[i], at, Some(b));
        let done = &m.mv[i];
        let (first, others) = match b {
            0 => return list,
            1 | 2 => (done[0], [list[0], list[1], list[1], list[1]]),
            _ => (done[2], [done[1], done[0], list[0], list[1]]),
        };
        let near = others.into_iter().find(|&v| v != first);
        [first, near.unwrap_or_default()]
    }
}
/// Up to two different vectors.
#[derive(Default)]
struct List {
    mv: [Mv; 2],
    count: usize,
}
impl List {
    fn add(&mut self, v: Mv) {
        if self.count == 0 || self.count == 1 && v != self.mv[0] {
            self.mv[self.count] = v;
            self.count += 1;
        }
    }

    fn extend<'a>(
        &mut self,
        mut neighbours: impl Iterator<Item = &'a Mi>,
        add: impl Fn(&mut Self, &Mi),
    ) {
        while self.count < 2
            && let Some(n) = neighbours.next()
        {
            add(self, n);
        }
    }

    fn primary<'b>(
        &mut self,
        r: u8,
        places: &[[i8; 2]],
        sub: Option<usize>,
        place: impl Fn([i8; 2]) -> Option<&'b Mi>,
    ) -> usize {
        let mut weight = 0;
        for &p in places {
            let Some(n) = place(p) else { continue };
            weight += match n.mode {
                NEAREST | NEAR => 0,
                ZERO => 3,
                NEW => 1,
                _ => 9,
            };
            let k = match sub {
                None => 3,
                Some(b) if p[1] == 0 => 2 + b % 2,
                Some(b) => 1 + b / 2 * 2,
            };

            self.same(n, r, k);
        }
        context(weight)
    }
    fn same(&mut self, n: &Mi, r: u8, k: usize) {
        if let Some(i) = n.refs.iter().position(|&v| v == r) {
            self.add(n.mv[i][k]);
        }
    }
    fn different(&mut self, n: &Mi, r: u8, h: &Header) {
        let turned = |v: Mv, from: u8| {
            if h.bias[from as usize] != h.bias[r as usize] {
                Mv {
                    y: v.y.wrapping_neg(),
                    x: v.x.wrapping_neg(),
                }
            } else {
                v
            }
        };
        let [a, b] = [n.mv[0][3], n.mv[1][3]];
        if n.refs[0] > 0 && n.refs[0] != r {
            self.add(turned(a, n.refs[0]));
        }
        if n.refs[1] > 0 && n.refs[1] != r && a != b {
            self.add(turned(b, n.refs[1]));
        }
    }
    fn clamped(self, [row, col]: [usize; 2], m: &Mi, h: &Header) -> [Mv; 2] {
        let range = |at: usize, size: u8, all: usize| {
            let low = -((at * 64) as i32) - 128;
            let high = (all as i32 - size as i32 - at as i32) * 64 + 128;
            (low, high.max(low))
        };
        let y = range(row, HIGH[m.size as usize], h.rows);
        let x = range(col, WIDE[m.size as usize], h.cols);
        let clamp = |v: Mv| Mv {
            y: (v.y as i32).clamp(y.0, y.1) as i16,
            x: (v.x as i32).clamp(x.0, x.1) as i16,
        };

        self.mv.map(clamp)
    }
}
fn context(weight: usize) -> usize {
    match weight {
        0 => 2,
        1 | 4 => 3,
        2 => 4,
        3 => 1,
        6 => 0,
        18 => 6,
        _ => 5,
    }
}

#[test]
fn alternate_vectors_reverse_bias_ignore_duplicates_and_stop_at_two() {
    let mut h = Header::default();
    h.bias[2] = true;
    let first = Mv { x: i16::MIN, y: 4 };
    let next = Mv { x: 5, y: 6 };
    let neighbour = Mi {
        refs: [2, 3],
        mv: [[first; 4], [first; 4]],
        ..Mi::default()
    };
    let mut list = List::default();
    list.different(&neighbour, 1, &h);
    assert_eq!(list.count, 1);
    assert_eq!(list.mv[0], Mv { x: i16::MIN, y: -4 });
    list.add(list.mv[0]);
    list.add(next);
    list.add(first);
    assert_eq!(list.mv[1], next);
}
