//! Picture reconstruction, filtering, concealment and presentation.
use super::*;

impl Decoder {
    /// Predict, transform and store the macroblock.
    pub(super) fn reconstruct(&mut self) {
        let i = self.index();
        self.done[i] = true;
        let [x, y] = self.at;
        if !self.mb.intra {
            self.predict();
            for (k, plane) in self.now.planes.iter_mut().enumerate() {
                let side = if k == 0 { 16 } else { 8 };
                let stride = self.now.stride >> u32::from(k > 0);
                let from = if k == 0 {
                    &self.ahead[0].y[..]
                } else {
                    &self.ahead[0].c[k - 1][..]
                };
                let out = &mut plane[y * side * stride + x * side..];
                for (o, p) in out.chunks_mut(stride).zip(from.chunks_exact(side)) {
                    o[..side].copy_from_slice(p)
                }
            }
        }
        for n in 0..6 {
            if !self.mb.intra && !self.mb.coded[n] {
                continue;
            }
            let k = if n < 4 { 0 } else { n - 3 };
            let mut stride = self.now.stride(k);
            let mut at = if n < 4 {
                (16 * y + 8 * (n / 2)) * stride + 16 * x + 8 * (n % 2)
            } else {
                8 * y * stride + 8 * x
            };
            if n < 4 && self.mb.interlaced {
                at = (16 * y + n / 2) * stride + 16 * x + 8 * (n % 2);
                stride *= 2
            }
            if self.mb.intra || self.transform != Transform::Windows || !self.windows_split(n) {
                transform::inverse(self.transform, &mut self.blocks[n])
            }
            let c = &mut self.blocks[n];
            let out = &mut self.now.planes[k][at..];
            if self.mb.intra {
                put(out, stride, c)
            } else {
                add(out, stride, c)
            }
            c.fill(0)
        }
    }
    /// Predict the macroblock from one or two pictures.
    fn predict(&mut self) {
        let edge = if self.stream.bugs.edge && matches!(self.flavour, Flavour::Mpeg4(_)) {
            self.size
        } else {
            self.count.map(|v| 16 * v)
        }
        .map(|v| v as i32);
        let overlapped = self.modes.overlapped && self.head.kind != Kind::B;
        let around = overlapped.then(|| self.around());
        let mb = &self.mb;
        let mut second = false;
        for (list, used) in [mb.forward, mb.backward].into_iter().enumerate() {
            let Some(f) = (if list == 0 { &self.last } else { &self.next }) else {
                continue;
            };
            if !used {
                continue;
            }
            let plane = |k: usize| Plane {
                data: &f.planes[k],
                stride: f.stride(k),
                size: edge.map(|v| v >> u32::from(k > 0)),
            };
            let motion = Motion {
                planes: [plane(0), plane(1), plane(2)],
                size: self.size.map(|v| v as i32),
                at: self.at.map(|v| v as i32),
                quarter: self.quarter,
                low: self.head.low && self.head.kind != Kind::B,
                bugs: self.stream.bugs,
            };
            let out = &mut self.ahead[second as usize];
            let v = &mb.vectors[list];
            if let Some(around) = &around {
                motion.overlapped(out, around)
            } else if let Some(shift) = self.ms.cubic() {
                motion.cubic(out, v[0], shift)
            } else {
                match mb.shape {
                    Shape::Whole if mb.global => motion.global(out, &self.head.warp),
                    Shape::Whole => motion.whole(out, v[0]),
                    Shape::Four => motion.four(out, *v),
                    Shape::Fields => motion.fields(out, [v[0], v[1]], mb.select[list]),
                }
            }
            if second {
                let [a, b] = &mut *self.ahead;
                a.mix(b)
            }
            second = true
        }
    }
    /// Vectors of the macroblock and those next to it.
    fn around(&self) -> [[Vector; 4]; 4] {
        let [x, y] = self.at;
        let [mw, _] = self.count;
        let i = self.corner(0);
        let stride = self.memory[0].stride;
        let v = |i: usize| self.now.vectors[i].map(i32::from);
        let m = self.index();
        let intra = |m: usize| self.now.kinds[m] & INTRA != 0;
        let mut out = [[[0; 2]; 4]; 4];
        for r in 0..2 {
            for c in 0..2 {
                out[r + 1][c + 1] = v(i + r * stride + c)
            }
        }
        out[3] = out[2];
        out[0] = out[1];
        if y > 0 && !intra(m - mw) {
            out[0][1] = v(i - stride);
            out[0][2] = v(i - stride + 1)
        }
        for r in 0..2 {
            let row = &mut out[r + 1];
            row[0] = row[1];
            row[3] = row[2];
            if x > 0 && !intra(m - 1) {
                row[0] = v(i + r * stride - 1)
            }
            if x + 1 < mw && !intra(m + 1) {
                row[3] = v(i + r * stride + 2)
            }
        }
        out
    }
    /// The filter between blocks, over the edges that are complete now.
    pub(super) fn smooth(&mut self) {
        let [x, y] = self.at;
        let i = self.index();
        let mw = self.count[0];
        let quant = |i: usize| {
            if self.now.kinds[i] & EMPTY != 0 {
                0
            } else {
                self.quants[i] as usize
            }
        };
        let bottom = y + 1 == self.count[1];
        let own = quant(i);
        let above = if y > 0 { quant(i - mw) } else { 0 };
        let corner = match above {
            0 if y > 0 && x > 0 => quant(i - mw - 1),
            q => q,
        };
        let beside = match own {
            0 if x > 0 => quant(i - 1),
            q => q,
        };
        let modified = self.modes.modified_quant;
        let chroma = |q: usize| {
            if modified {
                CHROMA_QUANT[q] as usize
            } else {
                q
            }
        };
        let planes = &mut self.now.planes;
        let stride = self.now.stride;
        let luma = (16 * y * stride + 16 * x) as isize;
        let colour = (8 * y * (stride / 2) + 8 * x) as isize;
        let s = stride as isize;
        let mut edge = |k: usize, at: isize, down: bool, q: usize| {
            if q > 0 {
                let stride = if k == 0 { stride } else { stride / 2 };
                deblock(&mut planes[k], at as usize, stride, down, STRENGTH[q])
            }
        };
        edge(0, luma + 8 * s, true, own);
        edge(0, luma + 8 * s + 8, true, own);
        if y > 0 {
            let q = if own > 0 { own } else { above };
            edge(0, luma, true, q);
            edge(0, luma + 8, true, q);
            edge(1, colour, true, chroma(q));
            edge(2, colour, true, chroma(q));
            edge(0, luma - 8 * s + 8, false, above);
            if x > 0 {
                edge(0, luma - 8 * s, false, corner);
                edge(1, colour - 4 * s, false, chroma(corner));
                edge(2, colour - 4 * s, false, chroma(corner));
            }
        }
        edge(0, luma + 8, false, own);
        if bottom {
            edge(0, luma + 8 * s + 8, false, own)
        }
        if x > 0 {
            edge(0, luma, false, beside);
            if bottom {
                edge(0, luma + 8 * s, false, beside);
                edge(1, colour, false, chroma(beside));
                edge(2, colour, false, chroma(beside));
            }
        }
    }
    /// Take what is missing from the last picture.
    pub(super) fn conceal(&mut self, m: &mut Media) {
        if self.done.iter().all(|&d| d) {
            return;
        }
        m.recovered += 1;
        let [mw, _] = self.count;
        let stride = self.memory[0].stride;
        for i in 0..self.done.len() {
            if self.done[i] {
                continue;
            }
            let (x, y) = (i % mw, i / mw);
            self.now.kinds[i] = 0;
            let v = self.memory[0].at(2 * x, 2 * y);
            for r in [v, v + stride] {
                self.now.vectors[r..r + 2].fill([0; 2])
            }
            for k in 0..3 {
                let side = if k == 0 { 16 } else { 8 };
                let stride = self.now.stride(k);
                for r in 0..side {
                    let at = (y * side + r) * stride + x * side;
                    let out = &mut self.now.planes[k][at..at + side];
                    match &self.last {
                        Some(f) => out.copy_from_slice(&f.planes[k][at..at + side]),
                        None => out.fill(128),
                    }
                }
            }
        }
    }
    pub(super) fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let [w, h] = self.size;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = Vec::with_capacity(w * h + 2 * cw * ch);
        for (k, p) in f.planes.iter().enumerate() {
            let (w, h) = if k == 0 { (w, h) } else { (cw, ch) };
            for row in p.chunks_exact(f.stride(k)).take(h) {
                out.extend_from_slice(&row[..w])
            }
        }
        let mut signal = m.signal;
        if let Flavour::Mpeg4(_) = self.flavour {
            signal.full |= self.stream.full;
            if let Some([p, t, c]) = self.stream.colour {
                (signal.primaries, signal.transfer, signal.matrix) = (p, t, c)
            }
        }
        m.picture_sized(out.into(), 8, color::Chroma::C420, signal, (w, h))
    }
}
