//! Choose references and the probability context for single or compound prediction.
use super::*;
struct Choices {
    fixed: u8,
    first: u8,
    second: u8,
    flip: bool,
}
impl Choices {
    fn new(h: &Header) -> Self {
        let (fixed, first, second) = if h.bias[1] == h.bias[2] {
            (3, 1, 2)
        } else if h.bias[1] == h.bias[3] {
            (2, 1, 3)
        } else {
            (1, 2, 3)
        };
        let flip = h.bias[fixed as usize];

        Self {
            fixed,
            first,
            second,
            flip,
        }
    }
    fn variable(&self, n: &Near) -> u8 {
        n.refs[(n.dual() && !self.flip) as usize]
    }
    fn paired(&self, a: &Near, b: &Near) -> usize {
        let (x, y) = (self.variable(a), self.variable(b));
        let second = self.second;
        if x == second && y == second {
            0
        } else if !b.dual() {
            self.two_singles(x, y)
        } else if !a.dual() {
            if y == second {
                1
            } else if x == second {
                2
            } else {
                4
            }
        } else if x == y {
            4
        } else {
            2
        }
    }
    fn two_singles(&self, x: u8, y: u8) -> usize {
        let (fixed, first) = (self.fixed, self.first);
        if (x == fixed && y == first) || (x == first && y == fixed) {
            4
        } else if x == y {
            3
        } else {
            1
        }
    }
    fn compound(&self, near: &[Near], count: usize) -> usize {
        match near {
            [] => 2,
            [a] => {
                let other = (self.variable(a) != self.second) as usize;
                if count == 2 {
                    1 + 2 * other
                } else {
                    (3 + a.dual() as usize) * other
                }
            }

            [a, b, ..] => self.paired(a, b),
        }
    }
}
impl Tile<'_, '_> {
    /// Choose the references. Neighbours are ordered by how many they use, as
    /// the contexts do not tell above from left.
    pub(super) fn references(&mut self, a: Near, l: Near) -> [u8; 2] {
        let choices = Choices::new(self.h);
        let mut both = [a, l];
        if !a.present {
            both.swap(0, 1);
        }
        let near = &mut both[..a.present as usize + l.present as usize];
        near.sort_unstable_by_key(|n| (n.dual(), !n.intra()));
        let near = &*near;
        let count = near.len();

        let compound = self.compound(near, choices.fixed);
        let intra = near.iter().filter(|n| n.intra()).count();
        // Intra neighbours come first.
        let near = &near[intra..];
        if compound {
            self.dual(choices, near, count)
        } else {
            self.single(near, count)
        }
    }
    fn dual(&mut self, choices: Choices, near: &[Near], count: usize) -> [u8; 2] {
        let Choices {
            fixed,
            first,
            second,
            flip,
        } = choices;
        let ctx = choices.compound(near, count);
        let (p, c) = (self.probs.comp_ref[ctx], &mut self.w.counts.comp_ref[ctx]);
        let r = if bit(&mut self.r, p, c) {
            second
        } else {
            first
        };

        if flip { [r, fixed] } else { [fixed, r] }
    }
    fn single(&mut self, near: &[Near], count: usize) -> [u8; 2] {
        let (one, two) = single(near, count);
        let mut read = |i: usize| {
            bit(
                &mut self.r,
                self.probs.single[i],
                &mut self.w.counts.single[i],
            )
        };
        if !read(2 * one) {
            [1, 0]
        } else {
            [2 + read(2 * two + 1) as u8, 0]
        }
    }

    fn compound(&mut self, near: &[Near], fixed: u8) -> bool {
        match self.h.modes.references {
            1 => true,
            2 => {
                let ctx = compound_context(near, fixed);
                let (p, c) = (self.probs.comp[ctx], &mut self.w.counts.comp[ctx]);

                bit(&mut self.r, p, c)
            }
            _ => false,
        }
    }
}
fn compound_context(near: &[Near], fixed: u8) -> usize {
    match near {
        [] => 1,
        [a] if a.dual() => 3,
        [a] => a.has(fixed),
        [a, ..] if a.dual() => 4,
        [a, b, ..] if b.dual() => 2 + (a.intra() || a.refs[0] == fixed) as usize,
        [a, b, ..] => a.has(fixed) ^ b.has(fixed),
    }
}
fn single(near: &[Near], count: usize) -> (usize, usize) {
    match near {
        [] => (2, 2),
        [a] if a.dual() => (
            1 + a.has(1),
            if count == 2 {
                1 + 2 * a.has(2)
            } else {
                3 * a.has(2)
            },
        ),
        [a] => (
            4 * a.has(1),
            if a.refs[0] == 1 {
                1 + count
            } else {
                4 * a.has(2)
            },
        ),

        [a, b, ..] => single_pair(a, b),
    }
}
fn single_pair(a: &Near, b: &Near) -> (usize, usize) {
    match (a, b) {
        (a, b) if a.dual() => (
            1 + (a.has(1) | b.has(1)),
            if a.refs == b.refs { 3 * a.has(2) } else { 2 },
        ),
        (a, b) if b.dual() => (
            3 * a.has(1) + b.has(1),
            match a.refs[0] {
                1 => 1 + 2 * b.has(2),
                2 => 3 + b.has(2),
                _ => b.has(2),
            },
        ),
        (a, b) => {
            let last = a.has(1) + b.has(1);
            let golden = a.has(2) + b.has(2);
            (2 * last, [2 * golden, 4 * golden, 3][last])
        }
    }
}

#[test]
fn compound_prediction_tracks_the_variable_reference_on_either_side() {
    for flip in [false, true] {
        let h = Header {
            bias: [false, !flip, !flip, flip],
            ..Header::default()
        };
        let choices = Choices::new(&h);
        let one = Near {
            refs: if flip { [1, 3] } else { [3, 1] },
            ..Near::default()
        };
        let two = Near {
            refs: if flip { [2, 3] } else { [3, 2] },
            ..Near::default()
        };
        assert_eq!(choices.compound(&[one, one], 2), 4);
        assert_eq!(choices.compound(&[one, two], 2), 2);
        assert_eq!(choices.compound(&[two, two], 2), 0);
        assert_eq!(single(&[one, two], 2), (2, 2));
    }
}
