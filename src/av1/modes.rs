//! Compound reference and blend syntax (AV1 sections 5.11 and 8.3).
use super::Symbols;
#[derive(Clone)]
pub(super) struct Modes {
    pub wedge: [[usize; 3]; 9],
    kind: [[usize; 3]; 5],
    refs: [[[usize; 3]; 8]; 3],
    pub mode: [[usize; 9]; 8],
    pub group: [[usize; 3]; 6],
    pub avg: [[usize; 3]; 6],
}
impl Default for Modes {
    fn default() -> Self {
        let bit = |v| [v, 32768, 0];
        Self {
            wedge: [23431, 13171, 11470, 9770, 9100, 8233, 6172, 11820, 7701].map(bit),
            kind: [1198, 2070, 9166, 7499, 22475].map(bit),
            refs: [
                [4946, 9468, 1503, 2235, 1423, 5284, 3865, 3128],
                [19891, 22441, 15160, 17182, 15175, 23152, 14173, 15270],
                [30731, 31059, 27544, 30606, 30489, 31774, 25120, 26710],
            ]
            .map(|v| v.map(bit)),
            mode: [
                [7760, 13823, 15808, 17641, 19156, 20666, 26891, 32768, 0],
                [10730, 19452, 21145, 22749, 24039, 25131, 28724, 32768, 0],
                [10664, 20221, 21588, 22906, 24295, 25387, 28436, 32768, 0],
                [13298, 16984, 20471, 24182, 25067, 25736, 26422, 32768, 0],
                [18904, 23325, 25242, 27432, 27898, 28258, 30758, 32768, 0],
                [10725, 17454, 20124, 22820, 24195, 25168, 26046, 32768, 0],
                [17125, 24273, 25814, 27492, 28214, 28704, 30592, 32768, 0],
                [13046, 23214, 24505, 25942, 27435, 28442, 29330, 32768, 0],
            ],
            group: [26607, 22891, 18840, 24594, 19934, 22674].map(bit),
            avg: [18244, 12865, 7053, 13259, 9334, 4644].map(bit),
        }
    }
}
impl Modes {
    pub fn reset(&mut self) {
        for v in self
            .kind
            .iter_mut()
            .chain(self.wedge.iter_mut())
            .chain(self.refs.iter_mut().flatten())
            .chain(self.group.iter_mut())
            .chain(self.avg.iter_mut())
        {
            v[2] = 0;
        }
        for v in &mut self.mode {
            v[8] = 0;
        }
    }
    pub fn select(
        &mut self,
        s: &mut Symbols,
        a: usize,
        b: usize,
        both: bool,
    ) -> Option<[usize; 2]> {
        let uni = |v: usize| v & 15 == 0 || v & 112 == 0;
        let same = usize::from((a & 15 == 0) == (b & 15 == 0));
        let ctx = if a != 0 && b != 0 {
            match (a.count_ones() > 1, b.count_ones() > 1) {
                (false, false) => 1 + 2 * same,
                (false, true) => {
                    if uni(b) {
                        3 + same
                    } else {
                        1
                    }
                }
                (true, false) => {
                    if uni(a) {
                        3 + same
                    } else {
                        1
                    }
                }
                (true, true) => match (uni(a), uni(b)) {
                    (false, false) => 0,
                    (true, true) => 3 + same,
                    _ => 2,
                },
            }
        } else if (a | b).count_ones() > 1 {
            let u = usize::from(uni(a | b));
            if both { 1 + 2 * u } else { 4 * u }
        } else {
            2
        };
        let bidirectional = s.read(&mut self.kind[ctx])? != 0;
        let mut pick = |idx: usize, l: usize, r: usize| {
            let n = |m: usize| (a & m).count_ones() + (b & m).count_ones();
            s.read(
                &mut self.refs[if n(l) < n(r) {
                    0
                } else if n(l) == n(r) {
                    1
                } else {
                    2
                }][idx],
            )
        };
        if bidirectional {
            let first = if pick(0, 3, 12)? == 0 {
                pick(1, 1, 2)?
            } else {
                2 + pick(2, 4, 8)?
            };
            let second = if pick(3, 48, 64)? == 0 {
                4 + pick(4, 16, 32)?
            } else {
                6
            };
            Some([first, second])
        } else if pick(5, 15, 112)? != 0 {
            Some([4, 6])
        } else if pick(6, 2, 12)? == 0 {
            Some([0, 1])
        } else {
            Some([0, 2 + pick(7, 4, 8)?])
        }
    }
}
pub(super) fn weight(a: i32, b: i32) -> i32 {
    let (x, y) = (b.abs().min(31), a.abs().min(31));
    let mut i = 3;
    if x * y != 0 {
        for (k, v) in [3, 5, 7].into_iter().enumerate() {
            if x.min(y) * v > x.max(y) * 2 {
                i = k;
                break;
            }
        }
    }
    let n = [9, 11, 12, 13][i];
    if x <= y { 16 - n } else { n }
}
