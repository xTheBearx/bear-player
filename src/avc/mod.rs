mod filter;
// Single-slice progressive 4:2:0 AVC. Keep reference pictures in YCbCr.
mod plane;
mod residual;
use super::{Media, bits::Bits};
use plane::Plane;
impl Bits<'_> {
    fn ue(&mut self) -> Option<usize> {
        let mut n = 0;
        while !self.flag()? {
            n += 1;
            if n > 24 {
                return None;
            }
        }
        Some((1 << n) - 1 + self.get(n)?)
    }
    fn se(&mut self) -> Option<i32> {
        let n = self.ue()? as i32;
        Some(if n % 2 == 0 { -n / 2 } else { (n + 1) / 2 })
    }
}
#[derive(Default)]
pub struct Decoder {
    w: usize,
    h: usize,
    crop_x: usize,
    crop_y: usize,
    width: usize,
    height: usize,
    frame_bits: usize,
    poc_bits: usize,
    qp: i32,
    chroma: i32,
    filter: bool,
    pps: bool,
    refs: Vec<[Plane; 3]>,
    capacity: usize,
    active: usize,
    fps: Option<f64>,
}
const INTRA: [usize; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28,
    35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20, 24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const INTER: [usize; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34,
    36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];
fn block(i: usize) -> (usize, usize) {
    ((i & 1) * 4 + (i & 4) * 2, (i & 2) * 2 + (i & 8))
}
impl Decoder {
    fn sps(&mut self, r: &mut Bits) -> Option<()> {
        if !matches!(r.get(8)?, 66 | 77) {
            return None;
        }
        r.skip(16)?;
        if r.ue()? != 0 {
            return None;
        }
        self.frame_bits = r.ue()? + 4;
        self.poc_bits = match r.ue()? {
            0 => r.ue()? + 4,
            2 => 0,
            _ => return None,
        };
        self.capacity = r.ue()?.max(1);
        if self.capacity > 16 {
            return None;
        }
        r.skip(1)?;
        self.w = (r.ue()? + 1) * 16;
        self.h = (r.ue()? + 1) * 16;
        if self.w > 8192
            || self.h > 8192
            || self.w * self.h * self.capacity > 100_000_000
            || !r.flag()?
        {
            return None;
        }
        r.skip(1)?;
        let (l, t, right, bottom) = if r.flag()? {
            let x = r.ue()? * 2;
            let a = r.ue()? * 2;
            let y = r.ue()? * 2;
            (x, y, a, r.ue()? * 2)
        } else {
            (0, 0, 0, 0)
        };
        self.crop_x = l;
        self.crop_y = t;
        self.width = self.w.checked_sub(l + right)?;
        self.height = self.h.checked_sub(t + bottom)?;
        if r.flag()? {
            if r.flag()? && r.get(8)? == 255 {
                r.skip(32)?
            }
            if r.flag()? {
                r.skip(1)?
            }
            if r.flag()? {
                r.skip(4)?;
                if r.flag()? {
                    r.skip(24)?
                }
            }
            if r.flag()? {
                r.ue()?;
                r.ue()?;
            }
            if r.flag()? {
                let tick = r.get(32)?;
                let clock = r.get(32)?;
                if tick != 0 {
                    self.fps = Some(clock as f64 / (tick * 2) as f64)
                }
            }
        }
        Some(())
    }
    fn pps(&mut self, r: &mut Bits) -> Option<()> {
        if r.ue()? != 0 || r.ue()? != 0 || r.get(2)? != 0 || r.ue()? != 0 {
            return None;
        }
        self.active = r.ue()? + 1;
        r.ue()?;
        if r.get(3)? != 0 {
            return None;
        }
        self.qp = 26 + r.se()?;
        r.se()?;
        self.chroma = r.se()?;
        self.filter = r.flag()?;
        if r.get(2)? != 0 {
            return None;
        }
        self.pps = true;
        Some(())
    }
    pub fn nal(&mut self, m: &mut Media, nal: &[u8]) -> Option<()> {
        let head = *nal.first()?;
        let kind = head & 31;
        if head & 128 != 0 {
            return None;
        }
        if !matches!(kind, 1 | 5 | 7 | 8) {
            return Some(());
        }
        let mut data = vec![];
        let mut zeros = 0;
        for &v in &nal[1..] {
            if zeros == 2 && v == 3 {
                zeros = 0;
                continue;
            }
            data.push(v);
            zeros = if v == 0 { zeros + 1 } else { 0 }
        }
        let mut r = Bits::new(&data);
        match kind {
            7 => self.sps(&mut r),
            8 => self.pps(&mut r),
            _ => self.slice(m, &mut r, kind == 5, head & 96 != 0),
        }
    }
    fn slice(&mut self, m: &mut Media, r: &mut Bits, idr: bool, reference: bool) -> Option<()> {
        if !self.pps || self.w == 0 || r.ue()? != 0 {
            return None;
        }
        let p = match r.ue()? {
            0 | 5 => true,
            2 | 7 => false,
            _ => return None,
        };
        if r.ue()? != 0 {
            return None;
        }
        r.skip(self.frame_bits)?;
        if idr {
            r.ue()?;
        }
        r.skip(self.poc_bits)?;
        if idr {
            self.refs.clear()
        }
        let mut active = self.active;
        if p {
            if r.flag()? {
                active = r.ue()? + 1
            }
            if active > self.capacity {
                return None;
            }
            if r.flag()? {
                return None;
            }
        }
        if reference {
            if idr {
                r.skip(2)?
            } else if r.flag()? {
                return None;
            }
        }
        let mut qp = self.qp + r.se()?;
        if !(0..=51).contains(&qp) {
            return None;
        }
        let filter = if self.filter { r.ue()? } else { 0 };
        let offset = if filter != 1 && self.filter {
            [r.se()? * 2, r.se()? * 2]
        } else {
            [0, 0]
        };
        if m.frames.is_empty() {
            m.dimensions(
                self.width,
                self.height,
                if m.fps == 1. {
                    self.fps.unwrap_or(25.)
                } else {
                    m.fps
                },
            )?
        }
        if (m.w, m.h) != (self.width, self.height) {
            return None;
        }
        let mut planes = [
            Plane::new(self.w, self.h),
            Plane::new(self.w / 2, self.h / 2),
            Plane::new(self.w / 2, self.h / 2),
        ];
        let cols = self.w / 16;
        let total = cols * (self.h / 16);
        let mut skip = 0;
        let mut read_run = true;
        let mut qps = vec![[0; 2]; total];
        let mut vectors = vec![None; total * 16];
        for mb in 0..total {
            let (mx, my) = (mb % cols, mb / cols);
            if p && read_run {
                skip = r.ue()?;
                if skip > total - mb {
                    return None;
                }
            }
            let skipped = skip > 0;
            let code = if skipped {
                skip -= 1;
                read_run = false;
                0
            } else {
                read_run = true;
                r.ue()?
            };
            let inter = p && code < 5;
            let ty = if inter {
                0
            } else if p {
                code - 5
            } else {
                code
            };
            if ty > 25 {
                return None;
            }
            if ty == 25 {
                r.skip((8 - r.pos % 8) % 8)?;
                for (j, plane) in planes.iter_mut().enumerate() {
                    let n = if j == 0 { 16 } else { 8 };
                    for y in my * n..my * n + n {
                        for x in mx * n..mx * n + n {
                            plane.data[y * plane.w + x] = r.get(8)? as u8;
                            let i = plane.index(x, y);
                            plane.counts[i] = 16
                        }
                    }
                }
                continue;
            }
            let (x, y) = (16 * mx, 16 * my);
            let mut cm = 0;
            if inter {
                let mut parts = vec![];
                match code {
                    0 => parts.push((0, 0, 4, 4)),
                    1 => parts.extend([(0, 0, 4, 2), (0, 2, 4, 2)]),
                    2 => parts.extend([(0, 0, 2, 4), (2, 0, 2, 4)]),
                    _ => {
                        for k in 0..4 {
                            let (w, h) = *[(2, 2), (2, 1), (1, 2), (1, 1)].get(r.ue()?)?;
                            for dy in (0..2).step_by(h) {
                                for dx in (0..2).step_by(w) {
                                    parts.push((2 * (k % 2) + dx, 2 * (k / 2) + dy, w, h))
                                }
                            }
                        }
                    }
                }
                let mut ids = [0usize; 4];
                if !skipped && code != 4 && active > 1 {
                    let count = match code {
                        0 => 1,
                        1 | 2 => 2,
                        _ => 4,
                    };
                    for id in &mut ids[..count] {
                        *id = if active == 2 { 1 - r.get(1)? } else { r.ue()? };
                        if *id >= active {
                            return None;
                        }
                    }
                }
                for (dx, dy, w, h) in parts {
                    let id = ids[match code {
                        0 => 0,
                        1 => dy / 2,
                        2 => dx / 2,
                        _ => dy / 2 * 2 + dx / 2,
                    }];
                    let prev = self.refs.get(id)?;
                    if prev[0].w != self.w || prev[0].data.len() != self.w * self.h {
                        return None;
                    }
                    let (gx, gy) = (mx * 4 + dx, my * 4 + dy);
                    let stride = cols * 4;
                    let pos = gy * stride + gx;
                    let a = if gx > 0 { vectors[pos - 1] } else { None };
                    let b = if gy > 0 { vectors[pos - stride] } else { None };
                    // An undecoded top-right partition uses the top-left candidate.
                    let c = if gy == 0 {
                        None
                    } else if gx + w < stride
                        && (dy == 0 || dx + w < 4 && vectors[pos - stride + w].is_some())
                    {
                        vectors[pos - stride + w]
                    } else if gx > 0 {
                        vectors[pos - stride - 1]
                    } else {
                        None
                    };
                    let matching =
                        |v: Option<(usize, [i32; 2])>| v.filter(|v| v.0 == id).map(|v| v.1);
                    let priority = match code {
                        1 if dy == 0 => b,
                        1 => a,
                        2 if dx == 0 => a,
                        2 => c,
                        _ => None,
                    };
                    let mut mv = [0i32; 2];
                    if !skipped
                        || gx > 0 && gy > 0 && a != Some((0, [0, 0])) && b != Some((0, [0, 0]))
                    {
                        let valid: Vec<[i32; 2]> =
                            [a, b, c].into_iter().filter_map(matching).collect();
                        if let Some(chosen) = matching(priority) {
                            mv = chosen
                        } else if gy == 0 {
                            mv = a.unwrap_or_default().1
                        } else if valid.len() == 1 {
                            mv = valid[0]
                        } else {
                            for j in 0..2 {
                                let mut z = [a, b, c].map(|v| v.unwrap_or_default().1[j]);
                                z.sort();
                                mv[j] = z[1]
                            }
                        }
                        if !skipped {
                            for v in &mut mv {
                                *v = v.checked_add(r.se()?)?;
                                if v.unsigned_abs() > 32768 {
                                    return None;
                                }
                            }
                        }
                    }
                    for line in 0..h {
                        vectors[pos + line * stride..pos + line * stride + w].fill(Some((id, mv)))
                    }
                    for j in 0..3 {
                        let scale = if j == 0 { 4 } else { 2 };
                        planes[j].motion(
                            &prev[j],
                            gx * scale,
                            gy * scale,
                            w * scale,
                            h * scale,
                            j != 0,
                            mv,
                        )
                    }
                }
                if skipped {
                    qps[mb] = [qp as usize, chroma_qp(qp + self.chroma)];
                    continue;
                }
            } else {
                if ty == 0 {
                    for i in 0..16 {
                        let (dx, dy) = block(i);
                        let pl = &mut planes[0];
                        let pred = pl.neighbors(x + dx, y + dy, true);
                        let mode = if r.flag()? {
                            pred
                        } else {
                            let v = r.get(3)?;
                            v + usize::from(v >= pred)
                        };
                        let index = pl.index(x + dx, y + dy);
                        pl.modes[index] = mode
                    }
                } else {
                    planes[0].predict(x, y, 16, (ty - 1) % 4)?
                }
                cm = r.ue()?;
                if cm > 3 {
                    return None;
                }
            }
            let cbp = if ty > 0 {
                ((ty - 1) / 4 % 3) * 16 + if ty > 12 { 15 } else { 0 }
            } else {
                *(if inter { &INTER } else { &INTRA }).get(r.ue()?)?
            };
            if cbp != 0 || ty > 0 {
                qp = (qp + r.se()?).rem_euclid(52)
            }
            let q = qp as usize;
            let pl = &mut planes[0];
            let dc = if ty > 0 {
                Some(residual::dc(
                    residual::read(r, pl.neighbors(x, y, false), 16)?.0,
                    q,
                    false,
                ))
            } else {
                None
            };
            for i in 0..16 {
                let (dx, dy) = block(i);
                let (a, b) = (x + dx, y + dy);
                let pos = pl.index(a, b);
                if ty == 0 && !inter {
                    pl.predict(a, b, 4, pl.modes[pos])?
                }
                let mut coeff = [0; 16];
                if cbp & (1 << (i / 4)) != 0 {
                    (coeff, pl.counts[pos]) =
                        residual::read(r, pl.neighbors(a, b, false), if ty > 0 { 15 } else { 16 })?
                }
                pl.add(
                    a,
                    b,
                    residual::inverse(coeff, q, dc.map(|v| v[dy + dx / 4])),
                )
            }
            let cq = chroma_qp(qp + self.chroma);
            qps[mb] = [q, cq];
            let mut chroma = [[0; 16]; 2];
            if cbp >= 16 {
                for d in &mut chroma {
                    *d = residual::dc(residual::read(r, 0, 4)?.0, cq, true)
                }
            }
            for j in 0..2 {
                let pl = &mut planes[j + 1];
                if !inter {
                    pl.predict(mx * 8, my * 8, 8, cm)?
                }
                for i in 0..4 {
                    let (a, b) = (mx * 8 + i % 2 * 4, my * 8 + i / 2 * 4);
                    let pos = pl.index(a, b);
                    let mut coeff = [0; 16];
                    if cbp >= 32 {
                        (coeff, pl.counts[pos]) = residual::read(r, pl.neighbors(a, b, false), 15)?
                    }
                    pl.add(a, b, residual::inverse(coeff, cq, Some(chroma[j][i])))
                }
            }
        }
        if filter != 1 {
            filter::deblock(&mut planes, &qps, &vectors, offset)
        }
        let mut raw = vec![];
        for (i, pl) in planes.iter().enumerate() {
            let sub = if i == 0 { 1 } else { 2 };
            let x = self.crop_x / sub;
            for row in pl
                .data
                .chunks_exact(pl.w)
                .skip(self.crop_y / sub)
                .take(m.h / sub)
            {
                raw.extend_from_slice(&row[x..x + m.w / sub])
            }
        }
        m.yuv(&raw, b"420")?;
        if reference {
            for pl in &mut planes {
                pl.modes = vec![];
                pl.counts = vec![]
            }
            self.refs.insert(0, planes);
            self.refs.truncate(self.capacity)
        }
        Some(())
    }
}
pub fn annex(m: &mut Media, b: &[u8]) -> Option<()> {
    let mut d = Decoder::default();
    let mut start = None;
    for (i, v) in b.windows(3).enumerate() {
        if v == [0, 0, 1] {
            if let Some(p) = start {
                d.nal(m, b.get(p..i)?)?
            }
            start = Some(i + 3)
        }
    }
    d.nal(m, b.get(start?..)?)
}
fn chroma_qp(q: i32) -> usize {
    let c = q.clamp(0, 51) as usize;
    if c < 30 {
        c
    } else {
        [
            29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
        ][c - 30]
    }
}
impl Decoder {
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if *b.first()? != 1 {
            return None;
        }
        let size = (*b.get(4)? as usize & 3) + 1;
        let mut count = (*b.get(5)? & 31) as usize;
        let mut p = 6;
        for group in 0..2 {
            if group == 1 {
                count = *b.get(p)? as usize;
                p += 1
            }
            for _ in 0..count {
                let n = u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize;
                p += 2;
                self.nal(m, b.get(p..p + n)?)?;
                p += n
            }
        }
        Some(size)
    }
    pub fn packet(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        while !b.is_empty() {
            let n = b
                .get(..size)?
                .iter()
                .fold(0usize, |a, &x| a * 256 + x as usize);
            self.nal(m, b.get(size..size + n)?)?;
            b = &b[size + n..]
        }
        (m.frames.len() == before + 1).then_some(())
    }
}
