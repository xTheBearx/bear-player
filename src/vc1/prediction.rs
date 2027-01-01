//! Motion compensation for progressive and interlaced pictures.

use super::*;

type Destination<'a> = (&'a mut Block, bool);

/// The second prediction of an average rounds the other way.
fn fast_uv(v: Vector, average: bool) -> Vector {
    v.map(|t| {
        if average {
            t + (t & 1) * t.signum()
        } else {
            t - (t & 1) * t.signum()
        }
    })
}

impl Area {
    fn square(size: usize) -> Self {
        Self {
            x: 0,
            y: 0,
            w: size,
            h: size,
            step: 1,
        }
    }
}

impl Work<'_> {
    fn reference(&self, dir: usize, parity: Option<usize>) -> Option<&Frame> {
        let p = self.p;
        let own = usize::from(p.bottom);
        let near = p.second && dir == 0 && parity == Some(1 - own);
        if near { self.pair } else { self.refs[dir] }
    }

    fn view(&self, dir: usize, plane: usize, parity: Option<usize>) -> Option<View<'_>> {
        let f = self.reference(dir, parity)?;
        let stride = f.strides[plane];
        let data = &f.planes[plane][..];
        // Advanced profile extends the coded size, the others whole
        // macroblocks.
        let (w, h) = if self.s.advanced {
            let half = usize::from(plane > 0);
            ((f.w + half) >> half, (f.h + half) >> half)
        } else {
            (stride, data.len() / stride)
        };
        Some(match parity {
            Some(n) => View {
                data: &data[n * stride..],
                stride: 2 * stride,
                w: w as i32,
                h: ((h + 1 - n) / 2) as i32,
                paired: false,
            },
            None => View {
                data,
                stride,
                w: w as i32,
                h: h as i32,
                paired: f.interlaced,
            },
        })
    }
    // Predict one plane of a part of a macroblock.
    fn predict(
        &self,
        (dir, parity): (usize, Option<usize>),
        (plane, k): (usize, usize),
        (mut v, area): (Vector, Area),
        (out, average): Destination<'_>,
    ) -> Option<()> {
        let size = if plane == 0 { 16 } else { 8 };
        let x = (k % self.mw * size + area.x) as i32;
        let y = (k / self.mw * size + area.y) as i32;
        let view = self.view(dir, plane, parity)?;
        if !self.s.advanced && plane == 0 {
            // Main profile repeats only one macroblock around the picture,
            // but keeps the position between samples.
            v[0] = 4 * (v[0] >> 2).clamp(-16 - x, view.w - x) + (v[0] & 3);
            v[1] = 4 * (v[1] >> 2).clamp(-16 - y, view.h - y) + (v[1] & 3);
        }
        let mode = (plane == 0 && self.p.cubic, self.p.rounding);
        view.fetch(((x, y), v), area, mode, (&mut out[plane], average));
        Some(())
    }

    fn shifted(&self, mut v: Vector, same: bool) -> (Vector, Option<usize>) {
        let p = self.p;
        let own = usize::from(p.bottom);
        // Lines of opposite fields lie half a line apart.
        if p.field() && !same {
            v[1] += 4 * own as i32 - 2
        }
        let parity = p.field().then_some(if same { own } else { 1 - own });
        (v, parity)
    }

    // Compensate a macroblock of a progressive picture or a field with one
    // vector or with four for luma.
    pub(super) fn compensate(
        &self,
        k: usize,
        dir: usize,
        split: bool,
        (out, average): Destination<'_>,
    ) -> Option<()> {
        let side = if split { 8 } else { 16 };
        for part in 0..if split { 4 } else { 1 } {
            if self.intra[k] & (32 >> part) != 0 {
                continue;
            }
            let i = 4 * k + part;
            let same = self.same[dir][i].unwrap_or(true);
            let area = Area {
                x: part % 2 * 8,
                y: part / 2 * 8,
                w: side,
                h: side,
                step: 1,
            };
            let (v, parity) = self.shifted(self.mv[dir][i], same);
            self.predict((dir, parity), (0, k), (v, area), (out, average))?;
        }
        self.chroma(k, dir, (out, average))
    }

    fn chroma(&self, k: usize, dir: usize, (out, average): Destination<'_>) -> Option<()> {
        let (v, same) = self.dominant(dir, k);

        let (mut v, parity) = self.shifted(v.map(halve), same);
        if self.s.fast_uv {
            v = fast_uv(v, average);
        }
        let area = Area::square(8);
        for plane in [1, 2] {
            self.predict((dir, parity), (plane, k), (v, area), (out, average))?
        }
        Some(())
    }
    // The vector for chroma: the median of those which refer to the field
    // that most of them use.
    pub(super) fn dominant(&self, dir: usize, k: usize) -> (Vector, bool) {
        let valid = |j: &usize| self.intra[k] & (32 >> j) == 0;
        let same = |j: &usize| self.same[dir][4 * k + j].unwrap_or(true);
        let most = 2 * (0..4).filter(valid).filter(same).count() >= 4 || !self.p.field();
        let list: Vec<Vector> = (0..4)
            .filter(valid)
            .filter(|j| same(j) == most)
            .map(|j| self.mv[dir][4 * k + j])
            .collect();
        let n = list.len();
        if n < 2 {
            return ([0; 2], most);
        }
        let v = std::array::from_fn(|axis| {
            let mut a = [i32::MAX; 4];
            for (a, v) in a.iter_mut().zip(&list) {
                *a = v[axis]
            }
            a.sort_unstable();
            (a[(n - 1) / 2] + a[n / 2]) / 2
        });
        (v, most)
    }
    // Vectors for the parts of a macroblock in an interlaced frame.
    pub(super) fn interlaced(
        &self,
        k: usize,
        dirs: [usize; 2],
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let quad = !self.paired[k]
            && self.mv[dirs[0]][4 * k..4 * k + 4]
                .windows(2)
                .any(|v| v[0] != v[1]);
        for plane in 0..3 {
            let size = if plane == 0 { 16 } else { 8 };
            if !self.paired[k] && !quad {
                let v = self.mv[dirs[0]][4 * k];
                let v = if plane == 0 { v } else { v.map(halve) };
                let area = Area::square(size);

                self.predict((dirs[0], None), (plane, k), (v, area), (out, average))?;
                continue;
            }
            for part in 0..4 {
                let dir = dirs[part / 2];
                self.interlaced_part((plane, k), dir, (part, quad), (out, average))?;
            }
        }
        Some(())
    }

    fn interlaced_part(
        &self,
        (plane, k): (usize, usize),
        dir: usize,
        (part, quad): (usize, bool),
        output: Destination<'_>,
    ) -> Option<()> {
        let size = if plane == 0 { 16 } else { 8 };
        let mut v = self.mv[dir][4 * k + part];
        let mut area = Area {
            x: part % 2 * size / 2,
            y: part / 2 * size / 2,
            w: size / 2,
            h: size / 2,
            step: 1,
        };
        if quad {
            if plane > 0 {
                v = v.map(halve)
            }

            return self.predict((dir, None), (plane, k), (v, area), output);
        }
        area.y = part / 2;
        area.step = 2;
        self.paired_prediction((dir, plane, k), v, area, output)
    }

    fn paired_prediction(
        &self,
        (dir, plane, k): (usize, usize, usize),
        mut v: Vector,
        area: Area,
        (out, average): Destination<'_>,
    ) -> Option<()> {
        let size = if plane == 0 { 16 } else { 8 };
        if plane > 0 {
            // Fields keep their parity in the integer part.
            const FIELD: [i32; 16] = [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12];
            v = [halve(v[0]), (v[1] >> 4) * 8 + FIELD[(v[1] & 15) as usize]]
        }

        let f = area.y;
        let line = (k / self.mw * size + f) as i32 + (v[1] >> 2);
        let view = self.view(dir, plane, Some((line & 1) as usize))?;
        let x = (k % self.mw * size + area.x) as i32;
        view.fetch(
            ((x, line >> 1), [v[0], v[1] & 3]),
            area,
            (plane == 0, self.p.rounding),
            (&mut out[plane], average),
        );
        Some(())
    }
}

#[test]
fn chroma_fast_path_rounds_toward_zero_then_away_when_averaging() {
    assert_eq!(fast_uv([-3, 5], false), [-2, 4]);
    assert_eq!(fast_uv([-3, 5], true), [-4, 6]);
    assert_eq!(fast_uv([-4, 8], true), [-4, 8]);
}
