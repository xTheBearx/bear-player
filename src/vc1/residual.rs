//! Coefficient decoding, intra block reconstruction and residual transforms.

use super::*;

struct Predictor {
    plane: usize,
    at: usize,
    above: bool,
    from: Option<Cell>,
}

fn intra_scan(p: &Params, used: bool, ac: bool, above: bool) -> &'static [usize; 64] {
    let own = matches!(p.kind, I | BI);
    let predicted = if own { ac } else { used };
    if p.interlaced && !used || !own && p.field() {
        &INTER_SCAN
    } else if !own && !p.interlaced {
        &INTER
    } else if !predicted {
        &SCAN
    } else if above {
        &FROM_TOP
    } else {
        &FROM_LEFT
    }
}

/// Signalled transform sizes and subblock mask, in scan order.
struct Transform {
    kind: usize,
    order: &'static [usize],
    tw: usize,
    th: usize,
    parts: usize,
    present: usize,
}

impl Work<'_> {
    fn escape_level(&mut self, b: &mut Bits) -> Option<(bool, usize, i32)> {
        let last = b.flag()?;
        if self.escape[0] == 0 {
            let short =
                self.p.q < 8 || !matches!(self.quant, QuantMap::Fixed | QuantMap::Implicit(_));
            self.escape[0] = if short {
                match b.get(3)? {
                    0 => 8 + b.get(2)?,
                    n => n,
                }
            } else {
                2 + unary(b, false, 6)?
            };
            self.escape[1] = 3 + b.get(2)?;
        }
        let run = b.get(self.escape[1])?;
        let negative = b.flag()?;
        let level = b.get(self.escape[0])? as i32;
        Some((last, run, if negative { -level } else { level }))
    }

    pub(super) fn level(&mut self, b: &mut Bits, n: usize) -> Option<(bool, usize, i32)> {
        let mut v = book(b, n)?;
        let mode = if v != 0 { 3 } else { unary(b, false, 2)? };
        if mode == 2 {
            return self.escape_level(b);
        }
        if mode < 2 {
            v = book(b, n)?;
            if v == 0 {
                return None;
            }
        }
        let run = (v >> 6 & 63) + if mode == 1 { v >> 20 } else { 0 };
        let level = (v & 63) + if mode == 0 { v >> 13 & 127 } else { 0 };
        let level = level as i32;
        Some((v & 4096 != 0, run, if b.flag()? { -level } else { level }))
    }
    // Where block `j` of a macroblock starts, and the distance of its lines.
    pub(super) fn place(&self, k: usize, j: usize) -> (usize, usize, usize) {
        let (x, y) = (k % self.mw, k / self.mw);
        let plane = j.saturating_sub(3);
        let stride = self.frame.strides[plane];
        let line = stride * self.step;
        let base = self.offset * stride;
        if j >= 4 {
            (plane, base + 8 * y * line + 8 * x, line)
        } else if self.fields[k] {
            let first = 16 * y + j / 2;
            (0, base + first * line + 16 * x + 8 * (j & 1), 2 * line)
        } else {
            let first = 16 * y + 8 * (j / 2);
            (0, base + first * line + 16 * x + 8 * (j & 1), line)
        }
    }
    pub(super) fn cell(&self, k: usize, j: usize) -> (usize, usize) {
        let (x, y) = (k % self.mw, k / self.mw);
        if j < 4 {
            (2 * x + j % 2, 2 * y + j / 2)
        } else {
            (x, y)
        }
    }

    fn outside(&self, q: usize) -> Option<Cell> {
        let p = self.p;
        let own = matches!(p.kind, I | BI);
        // Outside of the picture there is gray without smoothing.
        (own && !self.s.advanced).then(|| Cell {
            q,
            dc: if p.overlap {
                0
            } else {
                (1024 + dc_step(q) / 2) / dc_step(q)
            },
            ..Default::default()
        })
    }
    fn predictor(&self, k: usize, j: usize, q: usize) -> Predictor {
        let plane = j.saturating_sub(3);
        let cols = if j < 4 { 2 * self.mw } else { self.mw };
        let (x, y) = self.cell(k, j);
        let at = y * cols + x;
        let first = if j < 4 { 2 * self.top } else { self.top };
        let outside = self.outside(q);
        let half = |n| self.half(n);
        let get = |on: bool, at: usize| {
            if !on {
                return outside;
            }
            let c = self.cells[plane][at];
            (c.q != 0).then(|| c.scaled(q, &half))
        };
        let left = get(x > 0, at.wrapping_sub(1));
        let up = get(y > first, at.wrapping_sub(cols));
        let diagonal = get(x > 0 && y > first, at.wrapping_sub(cols + 1)).map_or(0, |c| c.dc);
        let above = match (&left, &up) {
            (Some(l), Some(u)) => (l.dc - diagonal).abs() < (diagonal - u.dc).abs(),
            _ => up.is_some(),
        };
        let from = if above { up } else { left };
        Predictor {
            plane,
            at,
            above,
            from,
        }
    }

    fn intra_dc(&self, b: &mut Bits, j: usize, q: usize, base: i32) -> Option<i32> {
        let p = self.p;
        let mut delta = book(b, p.dc + usize::from(j >= 4))?;
        if delta != 0 {
            let extra = 3usize.saturating_sub(q);
            delta = if delta == 119 {
                b.get(8 + extra)?
            } else {
                ((delta - 1) << extra) + 1 + b.get(extra)?
            };
        }
        let delta = delta as i32;
        let dc = base
            + if delta != 0 && b.flag()? {
                -delta
            } else {
                delta
            };
        Some(dc)
    }

    fn store_intra(&mut self, k: usize, j: usize, a: &[i32; 64]) {
        let p = self.p;
        let own = matches!(p.kind, I | BI);
        let (plane, start, line) = self.place(k, j);
        let wide = !self.wide[plane].is_empty();
        // Without advanced profile the level of gray is part of the DC,
        // unless the picture is smoothed.
        let gray = if own && !self.s.advanced && !p.overlap {
            0
        } else {
            128
        };
        for (i, row) in a.as_chunks::<8>().0.iter().enumerate() {
            let at = start + i * line;
            if wide {
                for (o, &v) in self.wide[plane][at..at + 8].iter_mut().zip(row) {
                    *o = v as i16
                }
            } else {
                for (o, &v) in self.frame.planes[plane][at..at + 8].iter_mut().zip(row) {
                    *o = (v + gray).clamp(0, 255) as u8
                }
            }
        }
    }

    fn intra_ac(
        &mut self,
        b: &mut Bits,
        books: usize,
        scan: &[usize; 64],
        a: &mut [i32; 64],
    ) -> Option<()> {
        let mut i = 1;
        loop {
            let (last, run, v) = self.level(b, books)?;
            i += run;
            a[*scan.get(i)?] = v;
            i += 1;
            if last {
                break;
            }
        }
        Some(())
    }

    fn dequantize_intra(&self, a: &mut [i32; 64], q: usize, dc: i32) {
        let scale = 2 * q as i32 + self.half(q);
        let dead = if self.p.uniform { 0 } else { q as i32 };
        for v in &mut a[1..] {
            *v = (*v * scale + v.signum() * dead).clamp(-2048, 2047)
        }
        a[0] = (dc * dc_step(q)).clamp(-2048, 2047);
        inverse(a, 8, 8);
    }

    // An intra block with DC and AC prediction from its neighbours.
    pub(super) fn intra_block(
        &mut self,
        b: &mut Bits,
        k: usize,
        j: usize,
        Intra { q, mask, ac }: Intra,
    ) -> Option<()> {
        let p = self.p;
        let pred = self.predictor(k, j, q);
        let used = ac && pred.from.is_some();
        let from = pred.from.unwrap_or_default();
        let dc = self.intra_dc(b, j, q, from.dc)?;
        let mut a = [0i32; 64];
        if mask & (32 >> j) != 0 {
            let scan = intra_scan(p, used, ac, pred.above);
            let books = if j < 4 { p.luma } else { p.chroma };
            self.intra_ac(b, books, scan, &mut a)?;
        }
        self.cells[pred.plane][pred.at] = pred.cell(q, dc, ac, &mut a);
        self.dequantize_intra(&mut a, q, dc);
        self.store_intra(k, j, &a);
        if let Some(e) = self.edges[pred.plane].get_mut(pred.at) {
            e.coded = 15
        }
        Some(())
    }
    pub(super) fn intra_all(&mut self, b: &mut Bits, k: usize, intra: Intra) -> Option<()> {
        self.intra[k] = 63;
        for j in 0..6 {
            self.intra_block(b, k, j, intra)?
        }
        Some(())
    }
}

impl Predictor {
    fn cell(&self, q: usize, dc: i32, ac: bool, a: &mut [i32; 64]) -> Cell {
        let from = self.from.unwrap_or_default();
        let above = self.above;
        let mut cell = Cell {
            q,
            dc,
            ..Default::default()
        };
        for i in 1..8 {
            if ac {
                a[if above { i } else { i * 8 }] += from.edges[usize::from(above)][i - 1]
            }
            cell.edges[0][i - 1] = a[i * 8];
            cell.edges[1][i - 1] = a[i];
        }

        cell
    }
}

impl Work<'_> {
    // Read the transform of the first block, or of all.
    pub(super) fn first_shape(&mut self, b: &mut Bits) -> Option<()> {
        self.shape = None;
        self.whole = None;
        if self.p.fixed.is_none() {
            let rate = usize::from(self.p.q >= 5) + usize::from(self.p.q >= 13);
            let code = CODES.first[rate].read(b)?;
            self.shape = Some((code % 8, code >= 8))
        }
        Some(())
    }
    fn transform_shape(&mut self, b: &mut Bits, rate: usize) -> Option<(usize, usize)> {
        let p = self.p;
        let shape = if let Some(kind) = p.fixed {
            (kind, 0)
        } else if let Some((code, all)) = self.shape {
            // Further blocks signal their coded part.
            self.shape = None;
            if all {
                self.whole = Some(SHAPE[code].0)
            }
            SHAPE[code]
        } else if let Some(kind) = self.whole {
            (kind, 0)
        } else {
            SHAPE[CODES.next[rate].read(b)?]
        };
        Some(shape)
    }

    fn residual_scan(&self, kind: usize) -> &'static [usize] {
        let p = self.p;
        if p.interlaced || p.field() {
            // Tables 242–245.
            match kind {
                0 => &INTER_SCAN,
                1 => &[
                    0, 8, 16, 24, 1, 9, 2, 17, 25, 10, 3, 18, 26, 4, 11, 19, 12, 5, 13, 20, 27, 6,
                    21, 28, 14, 22, 29, 7, 30, 15, 23, 31,
                ],
                2 => &[
                    0, 1, 2, 4, 8, 5, 12, 9, 6, 3, 16, 20, 24, 28, 13, 10, 17, 14, 21, 18, 25, 29,
                    7, 22, 11, 26, 15, 30, 19, 23, 27, 31,
                ],
                _ => &[0, 4, 8, 12, 1, 5, 9, 2, 13, 6, 10, 3, 14, 7, 11, 15],
            }
        } else {
            scan(kind, self.s.advanced)
        }
    }

    fn residual_transform(&mut self, b: &mut Bits) -> Option<Transform> {
        let p = self.p;
        let rate = usize::from(p.q >= 5) + usize::from(p.q >= 13);
        let (kind, part) = self.transform_shape(b, rate)?;
        let order = self.residual_scan(kind);
        let (tw, th) = [(8, 8), (8, 4), (4, 8), (4, 4)][kind];
        let parts = 64 / (tw * th);
        let present = match (kind, part) {
            (0, _) => 1,
            (3, _) => 1 + CODES.parts[rate].read(b)?,
            (_, 0) => [3, 1, 2][table(b)?],
            _ => part,
        };

        Some(Transform {
            kind,
            order,
            tw,
            th,
            parts,
            present,
        })
    }

    fn subblock(
        &mut self,
        b: &mut Bits,
        transform: &Transform,
        (scale, dead): (i32, i32),
    ) -> Option<[i32; 64]> {
        let p = self.p;
        let Transform { order, tw, th, .. } = *transform;
        let mut a = [0; 64];
        let mut i = 0;
        loop {
            let (last, run, v) = self.level(b, p.chroma)?;
            i += run;
            a[*order.get(i)?] = (v * scale + v.signum() * dead).clamp(-2048, 2047);
            i += 1;
            if last {
                break;
            }
        }
        inverse(&mut a, tw, th);

        Some(a)
    }

    fn add_subblock(
        &mut self,
        (plane, start, line): (usize, usize, usize),
        transform: &Transform,
        sub: usize,
        a: &[i32; 64],
    ) -> u8 {
        let mut coded = 0;
        let Transform { tw, th, .. } = *transform;
        let (ox, oy) = (sub * tw % 8, sub * tw / 8 * th);
        for y in (oy..oy + th).step_by(4) {
            for x in (ox..ox + tw).step_by(4) {
                coded |= 1 << (y / 4 * 2 + x / 4)
            }
        }
        for (y, row) in a.chunks_exact(tw).take(th).enumerate() {
            let at = start + (oy + y) * line + ox;
            for (o, &v) in self.frame.planes[plane][at..at + tw].iter_mut().zip(row) {
                *o = (*o as i32 + v).clamp(0, 255) as u8
            }
        }

        coded
    }

    // Residual of a predicted block, section 8.3.6.
    pub(super) fn residual(&mut self, b: &mut Bits, k: usize, j: usize, q: usize) -> Option<()> {
        let p = self.p;
        let transform = self.residual_transform(b)?;

        let (kind, parts) = (transform.kind, transform.parts);
        let place = self.place(k, j);
        let scale = 2 * q as i32 + self.half(q);
        let dead = if p.uniform { 0 } else { q as i32 };
        let mut coded = 0;
        for sub in 0..parts {
            if transform.present >> (parts - sub - 1) & 1 == 0 {
                continue;
            }

            let a = self.subblock(b, &transform, (scale, dead))?;
            coded |= self.add_subblock(place, &transform, sub, &a);
        }
        if p.interlaced {
            self.splits[k][j] = kind as u8
        }
        let (x, y) = self.cell(k, j);
        let cols = if j < 4 { 2 * self.mw } else { self.mw };
        let e = &mut self.edges[place.0][y * cols + x];
        e.coded = coded;
        e.split = kind as u8;
        Some(())
    }
}

#[test]
fn scan_order_respects_field_and_prediction_availability() {
    let intra = Params {
        kind: I,
        ..Params::default()
    };
    assert_eq!(intra_scan(&intra, false, false, false), &SCAN);
    assert_eq!(intra_scan(&intra, false, true, false), &FROM_LEFT);
    assert_eq!(intra_scan(&intra, true, true, true), &FROM_TOP);
    let frame = Params {
        kind: P,
        interlaced: true,
        ..Params::default()
    };
    assert_eq!(intra_scan(&frame, false, true, true), &INTER_SCAN);
    assert_eq!(intra_scan(&frame, true, true, true), &FROM_TOP);
    let field = Params {
        kind: B,
        pair: Some([P, B]),
        ..Params::default()
    };
    assert_eq!(intra_scan(&field, true, true, true), &INTER_SCAN);
    let predicted = Params {
        kind: P,
        ..Params::default()
    };
    assert_eq!(intra_scan(&predicted, true, true, true), &INTER);
}

#[test]
fn ac_prediction_updates_only_the_selected_edge_before_dequantization() {
    for above in [false, true] {
        let prediction = Predictor {
            plane: 0,
            at: 0,
            above,
            from: Some(Cell {
                edges: [[-2; 7], [5; 7]],
                ..Default::default()
            }),
        };
        let mut a = [3; 64];
        let cell = prediction.cell(7, 18, true, &mut a);
        let edges = if above {
            [[3; 7], [8; 7]]
        } else {
            [[1; 7], [3; 7]]
        };
        assert_eq!(cell.edges, edges);
        assert_eq!((cell.q, cell.dc, a[9]), (7, 18, 3));
    }
}
