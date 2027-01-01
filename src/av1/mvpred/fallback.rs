//! Additional spatial candidates when fewer than two vectors match.
use super::*;

#[derive(Default)]
struct Alternatives {
    same: [[Mv; 2]; 2],
    other: [[Mv; 2]; 2],
    same_n: [usize; 2],
    other_n: [usize; 2],
}
impl Alternatives {
    fn add(&mut self, refs: [i8; 2], r: i8, mv: Mv, turned: impl Fn(i8) -> Mv) {
        let Self {
            same,
            other,
            same_n,
            other_n,
        } = self;
        for (list, &reference) in refs.iter().enumerate() {
            if r == reference && same_n[list] < 2 {
                same[list][same_n[list]] = mv;
                same_n[list] += 1;
            } else if other_n[list] < 2 {
                other[list][other_n[list]] = turned(reference);
                other_n[list] += 1;
            }
        }
    }
    fn complete(self, s: &mut Stack) {
        let Self {
            same,
            other,
            same_n,
            other_n,
        } = self;
        let mut both = [[Mv::default(); 2]; 2];
        for list in 0..2 {
            let found = same[list][..same_n[list]]
                .iter()
                .chain(&other[list][..other_n[list]])
                .copied()
                .chain([s.global[list]; 2]);
            for (v, mv) in both.iter_mut().zip(found) {
                v[list] = mv;
            }
        }
        if s.count == 1 {
            s.mv[1] = both[(both[0] == s.mv[0]) as usize];
            s.weight[1] = 2;
        } else {
            s.mv[..2].copy_from_slice(&both);
            s.weight[..2].fill(2);
        }
        s.count = 2;
    }

    fn finish(self, s: &mut Stack, compound: bool) {
        if compound {
            self.complete(s);
        } else {
            for v in &mut s.mv[s.count..2.max(s.count)] {
                v[0] = s.global[0];
            }
        }
    }
}
impl Tile<'_, '_> {
    pub(super) fn extra_search(&self, s: &mut Stack, compound: bool) {
        let b = &self.b;
        let mut choices = Alternatives::default();
        let w4 = b.w4.min(16).min(self.h.mi_cols - b.col);
        let h4 = b.h4.min(16).min(self.h.mi_rows - b.row);
        let n = w4.min(h4);
        for pass in 0..2 {
            let mut i = 0;
            while i < n && s.count < 2 {
                let (row, col) = if pass == 0 {
                    (b.row as isize - 1, (b.col + i) as isize)
                } else {
                    ((b.row + i) as isize, b.col as isize - 1)
                };
                if !self.inside(row, col) {
                    break;
                }
                let c = self.at(row as usize, col as usize);

                self.add_alternative(s, &mut choices, c, compound);
                let size = c.size as usize;
                i += if pass == 0 { MI_W[size] } else { MI_H[size] } as usize;
            }
        }

        choices.finish(s, compound);
    }
    fn add_alternative(&self, s: &mut Stack, choices: &mut Alternatives, c: &Mi, compound: bool) {
        let refs = self.b.mi.refs;
        let bias = |r: i8| self.h.sign_bias[r.max(0) as usize];
        for k in 0..2 {
            let r = c.refs[k];
            if r <= 0 {
                continue;
            }
            let turned = |to: i8| {
                if bias(r) != bias(to) {
                    c.mv[k].negate()
                } else {
                    c.mv[k]
                }
            };
            if compound {
                choices.add(refs, r, c.mv[k], turned);
            } else {
                let mv = [turned(refs[0]), Mv::default()];
                if !s.mv[..s.count].contains(&mv) {
                    s.mv[s.count] = mv;
                    s.weight[s.count] = 2;
                    s.count += 1;
                }
            }
        }
    }
}

#[test]
fn when_first_choice_matches_existing_pair_take_next() {
    let same = Mv { x: 3, y: 4 };
    let next = Mv { x: 10, y: 20 };
    let mut options = Alternatives::default();
    options.add([1, 2], 1, same, |_| Mv::default());
    options.add([1, 2], 1, next, |_| Mv::default());
    let mut s = Stack::default();
    s.push([same, Mv::default()], 3);
    options.complete(&mut s);
    assert_eq!(s.count, 2);
    assert_eq!(s.mv[0], [same, Mv::default()]);
    assert_eq!(s.mv[1], [next, Mv::default()]);
    assert_eq!(&s.weight[..2], &[3, 2]);
}
