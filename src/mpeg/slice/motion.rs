//! Apply one direction of frame, field or dual-prime prediction.
use crate::mpeg::{
    Block, Coded, Current, FRAME, From, Lines, Motion, Prediction, TOP, Vector, other,
};

pub(super) struct Direction {
    kind: usize,
    index: usize,
    vectors: [Vector; 2],
    fields: [usize; 2],
    average: bool,
}

impl Direction {
    pub(super) fn new(m: &Motion, kind: usize, index: usize, average: bool) -> Self {
        Self {
            kind,
            index,
            vectors: m.vectors.map(|row| row[index]),
            fields: m.select.map(|row| row[index]),
            average,
        }
    }
}

const ALL: Lines = Lines {
    first: 0,
    step: 1,
    count: 16,
};

impl Lines {
    fn half(first: usize, step: usize) -> Self {
        Self {
            first,
            step,
            count: 8,
        }
    }
}
impl Prediction {
    fn at(at: (usize, usize), motion: Vector, lines: Lines) -> Self {
        Self { at, motion, lines }
    }
}

impl Coded<'_> {
    pub(super) fn motion(
        &self,
        current: &Current,
        place: (usize, usize),
        dir: Direction,
        out: &mut Block,
    ) -> Option<()> {
        let index = if self.p.kind == 3 { dir.index } else { 1 };
        let old = self.refs[index].map(From::Old);
        let at = (16 * place.0, 16 * place.1);
        if self.p.structure == FRAME {
            self.frame_motion(old?, at, &dir, out);
            return Some(());
        }
        // The second field of a frame may refer to the first one.
        let own = self.p.structure - TOP;
        let source = |field: usize| {
            if self.p.kind != 3 && current.fields != 0 && field != own {
                Some(From::Now(current))
            } else {
                old
            }
        };
        self.field_motion([source(0), source(1)], at, &dir, out)
    }

    fn frame_motion(
        &self,
        old: From<'_>,
        (x, y): (usize, usize),
        dir: &Direction,
        out: &mut Block,
    ) {
        let base = dir.vectors[0];
        if dir.kind == 2 {
            let p = Prediction::at((x, y), base, ALL);
            self.predict((old, None), p, out, dir.average);
            return;
        }
        for r in 0..2 {
            let lines = Lines::half(r, 2);
            let field = |v| Prediction::at((x, y / 2), v, lines);
            if dir.kind == 1 {
                let source = (old, Some(dir.fields[r]));
                self.predict(source, field(dir.vectors[r]), out, dir.average);
                continue;
            }
            // Dual prime uses the same field first, then its opposite.
            self.predict((old, Some(r)), field(base), out, false);
            let far = if self.p.top_first == (r == 0) { 1 } else { 3 };
            let v = other(base, dir.vectors[1], far, r);
            self.predict((old, Some(1 - r)), field(v), out, true);
        }
    }

    fn field_motion(
        &self,
        sources: [Option<From<'_>>; 2],
        at: (usize, usize),
        dir: &Direction,
        out: &mut Block,
    ) -> Option<()> {
        let source = |f: usize| Some((sources.get(f).copied().flatten()?, Some(f)));
        let base = dir.vectors[0];
        let full = |v| Prediction::at(at, v, ALL);
        match dir.kind {
            1 => self.predict(source(dir.fields[0])?, full(base), out, dir.average),
            2 => {
                for r in 0..2 {
                    let lines = Lines::half(8 * r, 1);
                    let p = Prediction::at((at.0, at.1 + 8 * r), dir.vectors[r], lines);
                    self.predict(source(dir.fields[r])?, p, out, dir.average);
                }
            }
            _ => {
                let own = self.p.structure - TOP;
                self.predict(source(own)?, full(base), out, false);
                let v = other(base, dir.vectors[1], 1, own);
                self.predict(source(1 - own)?, full(v), out, true);
            }
        }
        Some(())
    }
}

#[test]
fn backward_direction_preserves_both_field_selectors_and_vectors() {
    let m = Motion {
        vectors: [[[1, 2], [3, 4]], [[5, 6], [7, 8]]],
        select: [[0, 1], [1, 0]],
    };
    let dir = Direction::new(&m, 2, 1, true);
    assert_eq!(dir.vectors, [[3, 4], [7, 8]]);
    assert_eq!(dir.fields, [1, 0]);
    assert!(dir.average);
}
