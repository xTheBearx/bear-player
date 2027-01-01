//! Resampling when the reference dimensions differ from the current picture.
use super::super::{Scale, To, workspace::ROW};
use super::{Sampling, window};
use crate::av1::{paint::Paint, tables::SUBPEL};

struct Scaled {
    at: [i64; 2],
    step: [i64; 2],
    from: [i64; 2],
    size: [usize; 2],
    filter: [usize; 2],
}
impl Scaled {
    fn new(plan: &Sampling, s: Scale) -> Self {
        let [x, y] = plan.position;
        let (w, h) = (plan.a.w, plan.a.h);
        let start = |at: i64, scale: i64| {
            let v = (at + 8) * scale - (8 << 14);
            let r = (v.abs() + 128) >> 8;
            (if v < 0 { -r } else { r }) + 32
        };
        let (x, y) = (start(x, s.x), start(y, s.y));
        let [step_x, step_y] = s.step;
        let cols = (((w as i64 - 1) * step_x + 1023 + 1023) >> 10) as usize + 8;
        let rows = (((h as i64 - 1) * step_y + 1023) >> 10) as usize + 8;
        let at = [(x >> 10) - 3, (y >> 10) - 3];
        let from = [x & 1023, y & 1023];

        Self {
            at,
            step: s.step,
            from,
            size: [cols, rows],
            filter: plan.filter,
        }
    }

    fn horizontal(&self, (src, stride): (&[u16], usize), middle: &mut [i16], w: usize, first: u32) {
        let [cols, rows] = self.size;
        for (r, line) in middle.chunks_mut(ROW).take(rows).enumerate() {
            let src = &src[r * stride..][..cols];
            for (c, v) in line[..w].iter_mut().enumerate() {
                let p = self.from[0] + self.step[0] * c as i64;
                let f = &SUBPEL[self.filter[0]][(p >> 6 & 15) as usize];
                let near = &src[(p >> 10) as usize..][..8];
                let s: i32 = f.iter().zip(near).map(|(&f, &v)| f as i32 * v as i32).sum();
                *v = ((s + (1 << first >> 1)) >> first) as i16;
            }
        }
    }
    fn vertical(
        &self,
        middle: &[i16],
        [w, h]: [usize; 2],
        second: u32,
        mut put: impl FnMut(usize, usize, i32),
    ) {
        for r in 0..h {
            let p = self.from[1] + self.step[1] * r as i64;
            let f = &SUBPEL[self.filter[1]][(p >> 6 & 15) as usize];
            let top = (p >> 10) as usize * ROW;
            for c in 0..w {
                let s: i32 = (0..8)
                    .map(|i| f[i] as i32 * middle[top + i * ROW + c] as i32)
                    .sum();
                put(r, c, (s + (1 << second >> 1)) >> second);
            }
        }
    }
}
impl Paint<'_> {
    pub(super) fn scaled_motion(&mut self, plan: Sampling, s: Scale, to: To) {
        let sample = Scaled::new(&plan, s);
        let (a, r) = (plan.a, plan.r);
        let (w, h) = (a.w, a.h);
        let depth = self.s.depth;
        let first = if depth == 12 { 5 } else { 3 };
        let t = &mut self.t.inter;
        let max = (1 << depth) - 1;
        let Some(frame) = self.refs[r as usize - 1].as_deref() else {
            return;
        };
        frame.wait(sample.at[1] + sample.size[1] as i64, a.plane);
        let source = frame.planes[a.plane].view();
        let view = window(source, sample.at, sample.size, &mut t.edge);
        sample.horizontal(view, &mut t.middle, w, first);

        let compound = matches!(to, To::List(_));
        let second = if compound { 7 } else { 14 - first };
        let put = |r: usize, c: usize, v: i32| match to {
            To::List(i) => t.pred[i][r * ROW + c] = v as i16,
            To::Single => t.single[r * ROW + c] = v.clamp(0, max) as u16,
            To::Picture => {
                let p = &mut self.planes[a.plane];
                let at = (a.y + r) * p.stride + a.x + c;
                p.data[at] = v.clamp(0, max) as u16;
            }
        };
        sample.vertical(&t.middle, [w, h], second, put);
    }
}
