//! Warped, scaled and translational sample prediction.
use super::*;

impl Paint<'_> {
    /// The affine transformation that replaces plain motion, if any.
    pub(super) fn warp_model(&self, a: Area, r: i8) -> Option<([i32; 6], warp::Shear)> {
        let b = &self.b;
        if a.w < 8 || a.h < 8 || self.h.integer_mv || r <= 0 {
            return None;
        }
        if b.motion == Motion::Warped
            && let Some(model) = b.warp
        {
            return warp::shear(&model).map(|s| (model, s));
        }
        let (kind, model) = self.h.gm[r as usize];
        let global = matches!(b.mi.mode, modes::GLOBAL | modes::GLOBAL_GLOBAL);
        if !global || kind <= 1 || !self.scales[r as usize - 1].same() {
            return None;
        }
        warp::shear(&model).map(|s| (model, s))
    }
    pub(super) fn warp(&mut self, a: Area, r: i8, model: &[i32; 6], shear: warp::Shear, to: To) {
        let Some(frame) = self.refs[r as usize - 1].as_deref() else {
            return;
        };
        let depth = self.s.depth;
        let (sx, sy) = if a.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let compound = matches!(to, To::List(_));
        let first = if depth == 12 { 5 } else { 3 };
        let round = [first, if compound { 7 } else { 14 - first }];
        let max = (1 << depth) - 1;
        let t = &mut self.t.inter;
        for y in (0..a.h).step_by(8) {
            for x in (0..a.w).step_by(8) {
                let px = ((a.x + x + 4) << sx) as i64;
                let py = ((a.y + y + 4) << sy) as i64;
                let m = model.map(|v| v as i64);
                let dx = (m[2] * px + m[3] * py + m[0]) >> sx;
                let dy = (m[4] * px + m[5] * py + m[1]) >> sy;
                let at = [(dx >> 16) - 7, (dy >> 16) - 7];
                frame.wait(at[1] + 15, a.plane);
                let src = frame.planes[a.plane].view();
                let (view, stride) = window(src, at, [15, 15], &mut t.edge);
                let mut out = [[0; 8]; 8];
                let frac = [(dx & 0xffff) as i32, (dy & 0xffff) as i32];
                warp::block(view, stride, frac, shear, round, &mut out);
                match to {
                    To::List(i) => {
                        for (o, v) in t.pred[i][y * ROW + x..].chunks_mut(ROW).zip(&out) {
                            for (o, v) in o.iter_mut().zip(v) {
                                *o = *v as i16;
                            }
                        }
                    }
                    _ => {
                        let (o, stride) = match to {
                            To::Single => (&mut t.single[y * ROW + x..], ROW),
                            _ => {
                                let p = &mut self.planes[a.plane];
                                let stride = p.stride;
                                (p.from(a.x + x, a.y + y), stride)
                            }
                        };
                        for (o, v) in o.chunks_mut(stride).zip(&out) {
                            for (o, v) in o.iter_mut().zip(v) {
                                *o = (*v).clamp(0, max) as u16;
                            }
                        }
                    }
                }
            }
        }
    }
    /// Predict from a reference moved by a motion vector.
    pub(super) fn motion(&mut self, a: Area, mi: &Mi, list: usize, to: To) {
        let (w, h) = (a.w, a.h);
        let (sx, sy) = if a.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let mv = mi.mv[list];
        let depth = self.s.depth;
        let filter = |kind: u8, n: usize| match (n <= 4, kind) {
            (true, 0 | 2) => 4,
            (true, 1) => 5,
            _ => (kind as usize).min(3),
        };
        let (fh, fv) = (filter(mi.filter[1], w), filter(mi.filter[0], h));
        let x = ((a.x as i64) << 4) + ((2 * mv.x as i64) >> sx);
        let y = ((a.y as i64) << 4) + ((2 * mv.y as i64) >> sy);
        let r = mi.refs[list];
        let scale = match r {
            ..=0 => None,
            _ => Some(self.scales[r as usize - 1]).filter(|s| !s.same()),
        };

        if let Some(s) = scale {
            self.scaled_motion(a, r, s, [x, y], [fh, fv], to);
            return;
        }
        let t = &mut self.t.inter;
        let at = [(x >> 4) - 3, (y >> 4) - 3];
        let (cx, cy) = (
            &SUBPEL[fh][(x & 15) as usize],
            &SUBPEL[fv][(y & 15) as usize],
        );
        let filters = [(x & 15 != 0).then_some(cx), (y & 15 != 0).then_some(cy)];
        let need = [w + 7, h + 7];
        let (src, stride) = if r <= 0 {
            // Intra block copy reads the picture being written.
            let p = &self.planes[a.plane];
            let p = Plane {
                data: &p.data[..],
                stride: p.stride,
                w: (self.h.mi_cols * 4) >> sx,
                h: (self.h.mi_rows * 4) >> sy,
            };
            copy_window(p, at, need, &mut t.edge);
            (&t.edge[..], EDGE)
        } else {
            let Some(frame) = self.refs[r as usize - 1].as_deref() else {
                return;
            };
            frame.wait(at[1] + need[1] as i64, a.plane);
            window(frame.planes[a.plane].view(), at, need, &mut t.edge)
        };
        let size = (w, h);
        match to {
            To::List(i) => prepare(
                depth,
                src,
                stride,
                &mut t.pred[i],
                size,
                filters,
                &mut t.middle,
            ),
            To::Single => put(
                depth,
                src,
                stride,
                (&mut t.single, ROW),
                size,
                filters,
                &mut t.middle,
            ),
            To::Picture => {
                let p = &mut self.planes[a.plane];
                let stride_out = p.stride;
                let out = p.from(a.x, a.y);
                put(
                    depth,
                    src,
                    stride,
                    (out, stride_out),
                    size,
                    filters,
                    &mut t.middle,
                );
            }
        }
    }

    fn scaled_motion(
        &mut self,
        a: Area,
        r: i8,
        s: Scale,
        [x, y]: [i64; 2],
        [fh, fv]: [usize; 2],
        to: To,
    ) {
        let (w, h) = (a.w, a.h);
        let depth = self.s.depth;
        let first = if depth == 12 { 5 } else { 3 };
        let t = &mut self.t.inter;
        let max = (1 << depth) - 1;
        let Some(frame) = self.refs[r as usize - 1].as_deref() else {
            return;
        };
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
        frame.wait(at[1] + rows as i64, a.plane);
        let source = frame.planes[a.plane].view();
        let (src, stride) = window(source, at, [cols, rows], &mut t.edge);
        let from = [x & 1023, y & 1023];
        let second = if matches!(to, To::List(_)) {
            7
        } else {
            14 - first
        };
        let mut put = |r: usize, c: usize, v: i32| match to {
            To::List(i) => t.pred[i][r * ROW + c] = v as i16,
            To::Single => t.single[r * ROW + c] = v.clamp(0, max) as u16,
            To::Picture => {
                let p = &mut self.planes[a.plane];
                let at = (a.y + r) * p.stride + a.x + c;
                p.data[at] = v.clamp(0, max) as u16;
            }
        };
        for (r, line) in t.middle.chunks_mut(ROW).take(rows).enumerate() {
            let src = &src[r * stride..][..cols];
            for (c, v) in line[..w].iter_mut().enumerate() {
                let p = from[0] + step_x * c as i64;
                let f = &SUBPEL[fh][(p >> 6 & 15) as usize];
                let near = &src[(p >> 10) as usize..][..8];
                let s: i32 = f.iter().zip(near).map(|(&f, &v)| f as i32 * v as i32).sum();
                *v = ((s + (1 << first >> 1)) >> first) as i16;
            }
        }
        for r in 0..h {
            let p = from[1] + step_y * r as i64;
            let f = &SUBPEL[fv][(p >> 6 & 15) as usize];
            let top = (p >> 10) as usize * ROW;
            for c in 0..w {
                let s: i32 = (0..8)
                    .map(|i| f[i] as i32 * t.middle[top + i * ROW + c] as i32)
                    .sum();
                put(r, c, (s + (1 << second >> 1)) >> second);
            }
        }
    }
}
/// Reference samples starting at a position that may lie outside.
fn window<'a>(
    p: Plane<&'a [u16]>,
    at: [i64; 2],
    size: [usize; 2],
    edge: &'a mut [u16; EDGE * EDGE],
) -> (&'a [u16], usize) {
    let [x, y] = at;
    if x >= 0 && y >= 0 && x as usize + size[0] <= p.w && y as usize + size[1] <= p.h {
        return (&p.data[y as usize * p.stride + x as usize..], p.stride);
    }
    copy_window(p, at, size, edge);
    (&edge[..], EDGE)
}
/// Copy reference samples, repeating those at the borders.
fn copy_window(p: Plane<&[u16]>, at: [i64; 2], [w, h]: [usize; 2], edge: &mut [u16; EDGE * EDGE]) {
    let left = (-at[0]).clamp(0, w as i64) as usize;
    let have = (p.w as i64 - at[0].max(0)).clamp(0, (w - left) as i64) as usize;
    for (i, line) in edge
        .as_chunks_mut::<EDGE>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let y = (at[1] + i as i64).clamp(0, p.h as i64 - 1) as usize;
        let src = &p.row(y)[..p.w];
        line[..left].fill(src[0]);
        if have > 0 {
            let from = at[0].max(0) as usize;
            line[left..left + have].copy_from_slice(&src[from..from + have]);
        }
        line[left + have..w].fill(src[p.w - 1]);
    }
}
type Filters<'a> = [Option<&'a [i16; 8]>; 2];
type Middle = [i16; EDGE * ROW];
/// Filter samples of a depth of 8 bits, which fit in smaller sums, or more.
/// Most filters have only six taps.
fn sample_filter(
    depth: usize,
    src: &[u16],
    steps: (usize, usize),
    f: &[i16; 8],
    (out, stride): (&mut [i16], usize),
    size: (usize, usize),
    to: Round,
) {
    let [first, six @ .., last] = f;
    let inner = &src[steps.1..];
    match (depth == 8, first | last == 0) {
        (true, true) => weigh8(inner, steps, six, 128, (out, stride), size, to),
        (true, false) => weigh8(src, steps, f, 128, (out, stride), size, to),
        (_, true) => weigh(signed(inner), steps, six, out, stride, size, to),
        _ => weigh(signed(src), steps, f, out, stride, size, to),
    }
}
/// The second of two passes, from the lines of the first.
fn second_filter(
    middle: &Middle,
    f: &[i16; 8],
    (out, stride): (&mut [i16], usize),
    size: (usize, usize),
    to: Round,
) {
    let [first, six @ .., last] = f;
    if first | last == 0 {
        weigh(&middle[ROW..], (ROW, ROW), six, out, stride, size, to)
    } else {
        weigh(middle, (ROW, ROW), f, out, stride, size, to)
    }
}
/// Interpolate to samples. `src` starts 3 samples before the block.
fn put(
    depth: usize,
    src: &[u16],
    stride: usize,
    (out, out_stride): (&mut [u16], usize),
    (w, h): (usize, usize),
    filters: Filters,
    middle: &mut Middle,
) {
    let first = if depth == 12 { 5 } else { 3 };
    let max = ((1 << depth) - 1) as i16;
    let to = |half: i32, shift: u32| Round {
        range: [0, max],
        ..Round::by(half, shift)
    };
    let inner = &src[3 * stride + 3..];
    match filters {
        [None, None] => {
            for (o, s) in out.chunks_mut(out_stride).zip(inner.chunks(stride)).take(h) {
                o[..w].copy_from_slice(&s[..w]);
            }
        }
        [Some(f), None] => {
            // Both roundings at once.
            let half = (1 << first >> 1) + 64;
            let out = (signed_mut(out), out_stride);
            let src = &src[3 * stride..];
            sample_filter(depth, src, (stride, 1), f, out, (w, h), to(half, 7))
        }
        [None, Some(f)] => {
            let out = (signed_mut(out), out_stride);
            let steps = (stride, stride);
            sample_filter(depth, &src[3..], steps, f, out, (w, h), to(64, 7))
        }
        [Some(fx), Some(fy)] => {
            let round = Round::by(1 << first >> 1, first);
            let lines = (&mut middle[..], ROW);
            sample_filter(depth, src, (stride, 1), fx, lines, (w, h + 7), round);
            let second = 14 - first;
            let out = (signed_mut(out), out_stride);
            second_filter(middle, fy, out, (w, h), to(1 << second >> 1, second))
        }
    }
}
/// Interpolate for a compound prediction, keeping fractional bits.
fn prepare(
    depth: usize,
    src: &[u16],
    stride: usize,
    out: &mut [i16; ROW * ROW],
    (w, h): (usize, usize),
    filters: Filters,
    middle: &mut Middle,
) {
    let first = if depth == 12 { 5 } else { 3 };
    let round = Round::by(1 << first >> 1, first);
    let inner = &src[3 * stride + 3..];
    match filters {
        [None, None] => {
            for (o, s) in out.chunks_mut(ROW).zip(inner.chunks(stride)).take(h) {
                for (o, v) in o[..w].iter_mut().zip(&s[..w]) {
                    *o = (*v << (7 - first)) as i16;
                }
            }
        }
        [Some(f), None] => {
            let src = &src[3 * stride..];
            sample_filter(depth, src, (stride, 1), f, (out, ROW), (w, h), round)
        }
        [None, Some(f)] => {
            let steps = (stride, stride);
            sample_filter(depth, &src[3..], steps, f, (out, ROW), (w, h), round)
        }
        [Some(fx), Some(fy)] => {
            let lines = (&mut middle[..], ROW);
            sample_filter(depth, src, (stride, 1), fx, lines, (w, h + 7), round);
            second_filter(middle, fy, (out, ROW), (w, h), Round::by(64, 7))
        }
    }
}
