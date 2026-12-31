//! Temporal references and 8x8 motion field projection.
use super::*;
/// A reference whose motion is carried over to the current frame.
pub struct Source {
    motion: Field<Saved>,
    /// Backward references move the other way.
    sign: i32,
    /// Frames from the reference to the current frame, and from each of its
    /// own references to it.
    distance: i32,
    spans: [i32; 8],
}

impl Source {
    fn collect(
        out: &mut Vec<Self>,
        (s, h): (&Sequence, &Header),
        r: &Frame,
        (src, sign): (usize, i32),
    ) -> bool {
        let same = (r.header.mi_rows, r.header.mi_cols) == (h.mi_rows, h.mi_cols);
        let Some(motion) = r.motion.clone().filter(|_| same) else {
            return false;
        };
        let distance = s.distance(h.hints[src], h.order);
        if distance.abs() <= MAX_DISTANCE {
            out.push(Source {
                motion,
                sign,
                distance,
                spans: std::array::from_fn(|i| s.distance(h.hints[src], r.header.hints[i])),
            });
        }
        true
    }
    fn project_row(
        &self,
        (w8, h8): (usize, usize),
        y: usize,
        row: &[Saved],
        field: &mut [Projected],
    ) {
        for (x, v) in row.iter().enumerate() {
            let span = self.spans[v.reference as usize];
            if v.reference == 0 || !(1..=MAX_DISTANCE).contains(&span) {
                continue;
            }
            let p = project(v.mv, self.distance * self.sign, span as u8);
            let place = |at: usize, delta: i16, max: usize, off: i32| {
                let base = (at & !7) as i32;
                let v = at as i32 + self.sign * (delta as i32 / 64);
                (v >= 0 && v < max as i32 && v >= base - off && v < base + 8 + off)
                    .then_some(v as usize)
            };
            if let (Some(py), Some(px)) = (place(y, p.y, h8, 0), place(x, p.x, w8, 8)) {
                field[py * w8 + px] = Projected {
                    span: span as u8,
                    mv: v.mv,
                };
            }
        }
    }
}
/// Find the references that tell about the motion of a frame, in the order in
/// which they count.
pub fn sources(s: &Sequence, h: &Header, refs: &[Option<Arc<Frame>>; 7]) -> Option<Vec<Source>> {
    let mut out = vec![];
    let mut add = |src: usize, sign: i32| -> Option<bool> {
        let r = refs[src - 1].as_ref()?;

        Some(Source::collect(&mut out, (s, h), r, (src, sign)))
    };
    let last_alt = refs[0].as_ref()?.header.hints[ALTREF];
    if last_alt != h.hints[GOLDEN] {
        add(LAST, -1)?;
    }
    let mut left = 1;
    for r in [BWDREF, ALTREF2, ALTREF] {
        if s.distance(h.hints[r], h.order) > 0 && (r != ALTREF || left >= 0) && add(r, 1)? {
            left -= 1;
        }
    }
    if left >= 0 {
        add(LAST + 1, -1)?;
    }
    Some(out)
}
/// Estimate the motion field for 8 rows of 8x8 blocks, which motion never
/// leaves up or down. The field holds the rows of the whole frame.
pub fn motion_rows(sources: &[Source], h: &Header, top: usize, field: &mut [Projected]) {
    let (w8, h8) = (h.mi_cols / 2, h.mi_rows / 2);
    let end = (top + 8).min(h8);
    field[top * w8..end * w8].fill(Projected::default());
    for r in sources {
        let motion = r.motion.get(end);
        for (y, row) in motion.chunks_exact(w8).enumerate().take(end).skip(top) {
            r.project_row((w8, h8), y, row, field);
        }
    }
}
