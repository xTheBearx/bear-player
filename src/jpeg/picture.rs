//! Sampling, color and orientation of decoded JPEG planes.
use super::*;

fn apply_black(planes: &mut [u8], black: &[u8], pixels: usize, adobe: Option<u8>) {
    for (i, plane) in planes.chunks_mut(pixels).enumerate() {
        for (v, &k) in plane.iter_mut().zip(black) {
            let (a, k) = (i32::from(*v), i32::from(k));
            *v = match (adobe, i) {
                (Some(2), 0) => ((255 - a) * k * 257) >> 16,
                (Some(2), _) => (((128 - a) * k * 257) >> 16) + 128,
                (Some(_), _) => (a * k * 257) >> 16,
                (None, _) => ((255 - a) * (255 - k) * 257) >> 16,
            } as u8
        }
    }
}
impl Frame {
    fn direct_chroma(&self) -> Option<color::Chroma> {
        use color::Chroma::*;
        let p = &self.parts;
        // How often the samples of a component repeat.
        let ratio = |c: &Component| {
            (self.x.is_multiple_of(c.x) && self.y.is_multiple_of(c.y))
                .then(|| (self.x / c.x, self.y / c.y))
        };
        match p.len() {
            1 | 2 if ratio(&p[0]) == Some((1, 1)) => Some(Mono),
            3 if ratio(&p[0]) == Some((1, 1)) && ratio(&p[1]) == ratio(&p[2]) => {
                match ratio(&p[1]) {
                    Some((1, 1)) => Some(C444),
                    Some((2, 1)) => Some(C422),
                    Some((2, 2)) => Some(C420),
                    Some((1, 2)) => Some(C440),
                    Some((4, 1)) => Some(C411),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn plane(&self, c: &Component, direct: Option<color::Chroma>, first: bool, out: &mut Vec<u8>) {
        let (w, h) = self.output_size();
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let stride = (8 >> self.scale) * c.pitch * bytes;
        if let Some(chroma) = direct {
            let (dx, dy) = if first {
                (1, 1)
            } else {
                chroma.factors().unwrap_or((1, 1))
            };
            for row in c.samples.chunks(stride).take(h.div_ceil(dy)) {
                out.extend_from_slice(&row[..w.div_ceil(dx) * bytes])
            }
        } else {
            for y in 0..h {
                let row = &c.samples[y * c.y / self.y * stride..][..stride];
                for x in 0..w {
                    let at = x * c.x / self.x * bytes;
                    out.extend_from_slice(&row[at..at + bytes])
                }
            }
        }
    }
    fn rgb(&self, d: &Decoder) -> bool {
        let p = &self.parts;
        let named = p.len() == 3 && (p[0].id, p[1].id, p[2].id) == (b'R', b'G', b'B');
        p.len() >= 3 && (d.adobe == Some(0) && !d.jfif || named)
    }
    fn picture_planes(
        &self,
        d: &Decoder,
        direct: Option<color::Chroma>,
    ) -> (Vec<u8>, color::Chroma) {
        use color::Chroma::*;
        let (w, h) = self.output_size();
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let p = &self.parts;

        let rgb = self.rgb(d);
        let mut chroma = direct.unwrap_or(if p.len() < 3 { Mono } else { C444 });
        let mut planes = Vec::with_capacity(w * h * 3 * bytes);
        let order: &[usize] = match (chroma, rgb) {
            (Mono, _) => &[0],
            // Planes are in the order green, blue and red.
            (C444, true) => &[1, 2, 0],
            _ => &[0, 1, 2],
        };
        for &i in order {
            self.plane(&p[i], direct, i == 0, &mut planes)
        }
        if rgb && chroma == C444 {
            chroma = Rgb
        }
        if p.len() == 4 && self.depth == 8 {
            self.black(d, &mut planes, (&mut chroma, rgb), direct)
        }
        (planes, chroma)
    }
    fn black(
        &self,
        d: &Decoder,
        planes: &mut [u8],
        (chroma, rgb): (&mut color::Chroma, bool),
        direct: Option<color::Chroma>,
    ) {
        let (w, h) = self.output_size();
        // Four components are cyan, magenta, yellow and black, which Adobe
        // stores inverted, and the first three possibly as luma and chroma.
        let mut black = vec![];
        self.plane(&self.parts[3], direct, true, &mut black);
        if d.adobe != Some(2) {
            *chroma = color::Chroma::Rgb;
            if !rgb {
                planes.rotate_left(w * h)
            }
        }

        apply_black(planes, &black, w * h, d.adobe);
    }
    pub(super) fn picture(self, d: &Decoder) -> Picture {
        let (w, h) = self.output_size();
        let (planes, chroma) = self.picture_planes(d, self.direct_chroma());
        Picture {
            w,
            h,
            planes,
            depth: self.depth,
            chroma,
            limited: d.limited,
            damaged: self.damaged,
            orientation: d.orientation,
        }
    }
}
impl Picture {
    // The size of every plane.
    pub(super) fn sizes(&self) -> Vec<(usize, usize)> {
        let mut v = vec![(self.w, self.h)];
        if let Some((x, y)) = self.chroma.factors() {
            v.extend([(self.w.div_ceil(x), self.h.div_ceil(y)); 2])
        }
        v
    }
    // Build all planes from samples at positions of the old ones.
    fn map(
        &mut self,
        size: (usize, usize),
        chroma: color::Chroma,
        at: impl Fn((usize, usize), (usize, usize), usize, usize) -> (usize, usize),
    ) {
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let old = std::mem::take(&mut self.planes);
        let sizes = self.sizes();
        (self.w, self.h) = size;
        self.chroma = chroma;
        let mut start = 0;
        for (from, to) in sizes.into_iter().zip(self.sizes()) {
            for y in 0..to.1 {
                for x in 0..to.0 {
                    let (x, y) = at(from, to, x, y);
                    let i = start + (y * from.0 + x) * bytes;
                    self.planes.extend_from_slice(&old[i..i + bytes])
                }
            }
            start += from.0 * from.1 * bytes
        }
    }
    /// Cut or extend by up to a macroblock, or scale to any other size.
    pub(super) fn fit(&mut self, w: usize, h: usize) {
        if (self.w, self.h) == (w, h) {
            return;
        }
        let near = self.w.abs_diff(w) < 16 && self.h.abs_diff(h) < 16;
        self.map((w, h), self.chroma, |from, to, x, y| {
            if near {
                (x.min(from.0 - 1), y.min(from.1 - 1))
            } else {
                (x * from.0 / to.0, y * from.1 / to.1)
            }
        })
    }
    fn expand_411(&mut self) {
        let (w, h) = (self.w, self.h);
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let mut out = self.planes[..w * h * bytes].to_vec();
        for row in self.planes[w * h * bytes..].chunks(w.div_ceil(4) * bytes) {
            for x in 0..w {
                out.extend_from_slice(&row[x / 4 * bytes..][..bytes])
            }
        }
        (self.planes, self.chroma) = (out, color::Chroma::C444)
    }
    /// Turn the picture as its camera was held.
    pub(in super::super) fn upright(&mut self) {
        use color::Chroma::*;
        let kind = std::mem::replace(&mut self.orientation, 1);
        if kind == 1 {
            return;
        }
        let turned = kind > 4;
        if turned && self.chroma == C411 {
            self.expand_411();
        }
        let (size, chroma) = if turned {
            let chroma = match self.chroma {
                C422 => C440,
                C440 => C422,
                c => c,
            };
            ((self.h, self.w), chroma)
        } else {
            ((self.w, self.h), self.chroma)
        };
        self.map(size, chroma, |(w, h), _, x, y| match kind {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (y, h - 1 - x),
            7 => (w - 1 - y, h - 1 - x),
            _ => (w - 1 - y, x),
        })
    }
    pub(in super::super) fn show(&self, m: &mut Media) -> Option<()> {
        let signal = color::Signal {
            full: !self.limited || self.chroma == color::Chroma::Rgb,
            ..Default::default()
        };
        m.picture(&self.planes, self.depth, self.chroma, signal)
    }
}

pub(super) fn join_fields(
    mut first: Picture,
    second: Option<Picture>,
    polarity: u8,
    lines: usize,
) -> Picture {
    // Odd lines, counted from zero, are the first polarity.
    let bottom = usize::from(polarity == 1);
    let bytes = if first.depth == 8 { 1 } else { 2 };
    let mut planes = vec![];
    let mut start = 0;
    first.damaged |= second.as_ref().is_none_or(|b| b.damaged);
    let sizes = first.sizes();
    first.h = 2 * lines;
    for ((w, h), (_, rows)) in sizes.into_iter().zip(first.sizes()) {
        let line = w * bytes;
        for y in 0..rows {
            let from = match &second {
                Some(b) if y % 2 != bottom => b,
                _ => &first,
            };
            planes.extend_from_slice(&from.planes[start + y / 2 * line..][..line])
        }
        start += h * line
    }
    first.planes = planes;
    first
}
