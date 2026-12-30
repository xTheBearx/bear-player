//! Motion compensation for progressive and interlaced pictures.

use super::*;

impl Work<'_> {
    fn view(&self, dir: usize, plane: usize, parity: Option<usize>) -> Option<View<'_>> {
        let p = self.p;
        let own = usize::from(p.bottom);
        let near = p.second && dir == 0 && parity == Some(1 - own);
        let f = if near { self.pair } else { self.refs[dir] }?;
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
        dir: usize,
        plane: usize,
        k: usize,
        mut v: Vector,
        parity: Option<usize>,
        area: Area,
        out: &mut Block,
        average: bool,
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
        view.fetch((x, y), v, area, mode, &mut out[plane], average);
        Some(())
    }
    // Compensate a macroblock of a progressive picture or a field with one
    // vector or with four for luma.
    pub(super) fn compensate(
        &self,
        k: usize,
        dir: usize,
        split: bool,
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let p = self.p;
        let own = usize::from(p.bottom);
        let parity = |same: bool| p.field().then_some(if same { own } else { 1 - own });
        // Lines of opposite fields lie half a line apart.
        let shift = |mut v: Vector, same: bool| {
            if p.field() && !same {
                v[1] += 4 * own as i32 - 2
            }
            v
        };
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
            let v = shift(self.mv[dir][i], same);
            self.predict(dir, 0, k, v, parity(same), area, out, average)?
        }
        let (v, same) = self.dominant(dir, k);
        let mut v = shift(v.map(halve), same);
        if self.s.fast_uv {
            // The second prediction of an average rounds the other way.
            v = v.map(|t| {
                if average {
                    t + (t & 1) * t.signum()
                } else {
                    t - (t & 1) * t.signum()
                }
            })
        }
        let area = Area {
            x: 0,
            y: 0,
            w: 8,
            h: 8,
            step: 1,
        };
        for plane in [1, 2] {
            self.predict(dir, plane, k, v, parity(same), area, out, average)?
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
                let area = Area {
                    x: 0,
                    y: 0,
                    w: size,
                    h: size,
                    step: 1,
                };
                self.predict(dirs[0], plane, k, v, None, area, out, average)?;
                continue;
            }
            for part in 0..4 {
                let dir = dirs[part / 2];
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
                    self.predict(dir, plane, k, v, None, area, out, average)?;
                    continue;
                }
                if plane > 0 {
                    // Fields keep their parity in the integer part.
                    const FIELD: [i32; 16] = [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12];
                    v = [halve(v[0]), (v[1] >> 4) * 8 + FIELD[(v[1] & 15) as usize]]
                }
                let f = part / 2;
                let line = (k / self.mw * size + f) as i32 + (v[1] >> 2);
                let view = self.view(dir, plane, Some((line & 1) as usize))?;
                area.y = f;
                area.step = 2;
                let x = (k % self.mw * size + area.x) as i32;
                view.fetch(
                    (x, line >> 1),
                    [v[0], v[1] & 3],
                    area,
                    (plane == 0, self.p.rounding),
                    &mut out[plane],
                    average,
                );
            }
        }
        Some(())
    }
}
