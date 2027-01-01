//! Explicit VVC motion vectors, predictor selection and precision.
use super::*;
/// Vectors sent for a prediction list.
#[derive(Clone, Copy, Default)]
struct Sent {
    /// Reference picture, if the list is used.
    index: Option<usize>,
    delta: [Vector; 3],
    second: bool,
}
impl Worker<'_> {
    /// Motion with explicit pictures and differences of the vectors.
    pub(super) fn sent_unit(&mut self, u: &mut Cu) -> Option<()> {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let (uses, points, pair) = self.motion_direction(u);
        let both = uses == [true; 2];
        let sent = self.motion_vectors(uses, points, pair);
        let affine = points > 1;
        let precise = self.motion_precision(&sent, affine);
        let mut m = Motion::INTRA;
        m.half = precise == 3;
        for (r, s) in m.refs.iter_mut().zip(&sent) {
            *r = s.index.map_or(-1, |i| i as i8)
        }
        if s.bcw && both && w * h >= 256 && !self.weighted(&m) {
            let most = if self.refs.past { 4 } else { 2 };
            m.weight = self.c.index(most, BCW) as u8
        }
        if affine {
            self.sent_affine(u, m, (points, precise), sent.map(|s| (s.delta, s.second)));
            return Some(());
        }
        for (l, s) in sent.iter().enumerate() {
            if let Some(i) = s.index {
                let v = self.predicted(u, (l, i), precise, s.second as usize);
                m.v[l] = (v + s.delta[0].map(|v| v << precise)).wrap()
            }
        }
        self.whole(u, m, false, pair.is_none());
        Some(())
    }
    fn motion_direction(&mut self, u: &Cu) -> ([bool; 2], usize, Option<[i8; 2]>) {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let mut uses = [true, false];
        if self.sh.kind == B {
            let context = 7 - ((1 + u.unit.w as usize + u.unit.h as usize) >> 1);
            if w + h != 12 && self.c.bin(DIRECTION + context) {
                uses[1] = true
            } else if self.c.bin(DIRECTION + 5) {
                uses = [false, true]
            }
        }
        let both = uses == [true; 2];
        let mut points = 1;
        if s.affine && w >= 16 && h >= 16 && self.c.bin(AFFINE + self.varied(u)) {
            points = 2 + (s.affine6 && self.c.bin(AFFINE_SIX)) as usize
        }
        let pair = self
            .refs
            .pair
            .filter(|_| s.smvd && !self.h.no_second_mvd && both && points == 1)
            .filter(|_| self.c.bin(SMVD));
        (uses, points, pair)
    }
    fn reference_index(&mut self, l: usize, pair: Option<[i8; 2]>) -> usize {
        let count = self.refs.list[l].len();
        match pair {
            Some(p) => p[l] as usize,
            None => {
                let mut n = 0;
                while n + 1 < count
                    && if n < 2 {
                        self.c.bin(REFERENCE + n)
                    } else {
                        self.c.bypass()
                    }
                {
                    n += 1
                }
                n
            }
        }
    }
    fn motion_vectors(
        &mut self,
        uses: [bool; 2],
        points: usize,
        pair: Option<[i8; 2]>,
    ) -> [Sent; 2] {
        let both = uses == [true; 2];
        let mut sent = [Sent::default(); 2];
        for l in 0..2 {
            if !uses[l] {
                continue;
            }
            let index = self.reference_index(l, pair);
            let mut delta = [Vector::ZERO; 3];
            if l == 1 && pair.is_some() {
                delta[0] = sent[0].delta[0].map(|v| -v)
            } else if l == 0 || !both || !self.h.no_second_mvd {
                for v in &mut delta[..points] {
                    *v = self.difference()
                }
            }
            sent[l] = Sent {
                index: Some(index),
                delta,
                second: self.c.bin(MVP),
            }
        }
        sent
    }
    fn motion_precision(&mut self, sent: &[Sent; 2], affine: bool) -> u32 {
        let s = self.s;
        let moves = sent.iter().flat_map(|s| s.delta).any(|v| v != Vector::ZERO);
        let mut precise = 2;
        if moves
            && if affine { s.affine_amvr } else { s.amvr }
            && self.c.bin(AMVR + affine as usize)
        {
            precise = if affine {
                [0, 4][self.c.bin(AMVR_PRECISION + 2) as usize]
            } else if !self.c.bin(AMVR_PRECISION) {
                3
            } else {
                4 + 2 * self.c.bin(AMVR_PRECISION + 1) as u32
            }
        }
        precise
    }
}
