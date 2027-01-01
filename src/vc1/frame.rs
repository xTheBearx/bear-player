//! Frame allocation, reference lighting and output conversion.

use super::*;

impl Frame {
    pub(super) fn new(w: usize, h: usize, interlace: bool) -> Self {
        let cols = w.div_ceil(16);
        let rows = if interlace {
            2 * h.div_ceil(32)
        } else {
            h.div_ceil(16)
        };
        Self {
            w,
            h,
            planes: [256, 64, 64].map(|n| vec![128; cols * rows * n]),
            strides: [16 * cols, 8 * cols, 8 * cols],
            motion: vec![Default::default(); cols * rows],
            ..Default::default()
        }
    }
    // Change the light of all lines or of one field.
    pub(super) fn relight(&mut self, parity: Option<usize>, light: (i32, i32)) {
        if self.shown.is_none() {
            self.shown = Some(self.planes.clone())
        }
        let maps = lighting_maps(light);
        for (i, plane) in self.planes.iter_mut().enumerate() {
            let map = &maps[i.min(1)];
            let step = if parity.is_some() { 2 } else { 1 };
            for line in plane
                .chunks_exact_mut(self.strides[i])
                .skip(parity.unwrap_or(0))
                .step_by(step)
            {
                for v in line {
                    *v = map[*v as usize]
                }
            }
        }
    }
    // Match the sample range of a picture that refers to this one.
    pub(super) fn rescale(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        if self.shown.is_none() {
            self.shown = Some(self.visible())
        }
        self.reduced = reduced;
        for v in self.planes.iter_mut().flatten() {
            *v = if reduced {
                (((*v as i32 - 128) >> 1) + 128) as u8
            } else {
                expand(*v)
            }
        }
    }
    fn visible(&self) -> [Vec<u8>; 3] {
        let mut planes = self.planes.clone();
        if self.reduced {
            planes.iter_mut().flatten().for_each(|v| *v = expand(*v))
        }
        planes
    }
}
fn expand(v: u8) -> u8 {
    (2 * v as i32 - 128).clamp(0, 255) as u8
}
impl Decoder {
    /// Show the result of the last packet once more.
    pub(crate) fn present(&self, m: &mut Media) -> Option<()> {
        let f = self.last.as_ref()?;
        self.show(m, f)
    }
    /// Show the newest reference.
    pub(crate) fn present_reference(&self, m: &mut Media) -> Option<()> {
        self.show(m, self.refs[1].as_ref()?)
    }
    fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let s = &self.s;
        // Containers may give a smaller visible size.
        if m.w > s.w || m.h > s.h {
            return None;
        }
        let full;
        let planes = if let Some(p) = &f.shown {
            p
        } else if f.reduced {
            full = f.visible();
            &full
        } else {
            &f.planes
        };
        let mut data = Vec::with_capacity(m.w * m.h * 3 / 2);
        for (i, plane) in planes.iter().enumerate() {
            f.append(&mut data, s, (m.w, m.h), (i, plane));
        }
        m.picture(&data, 8, Chroma::C420, m.signal)
    }
}
impl Frame {
    fn append(
        &self,
        data: &mut Vec<u8>,
        s: &Sequence,
        (w, h): (usize, usize),
        (i, plane): (usize, &[u8]),
    ) {
        let n = self.strides[i];
        let half = usize::from(i > 0);
        let (w, h) = ((w + half) >> half, (h + half) >> half);
        let start = data.len();
        if (self.w, self.h) == (s.w, s.h) {
            for row in plane.chunks_exact(n).take(h) {
                data.extend_from_slice(&row[..w])
            }
        } else {
            // A picture coded at a reduced size.
            let rows = plane.len() / n;
            for y in 0..h {
                let row = &plane[(y * self.h / s.h).min(rows - 1) * n..][..n];
                data.extend((0..w).map(|x| row[(x * self.w / s.w).min(n - 1)]))
            }
        }
        if let Some(scale) = s.maps[half] {
            for v in &mut data[start..] {
                let value = ((*v as i32 - 128) * scale + 4) >> 3;
                *v = (value + 128).clamp(0, 255) as u8
            }
        }
    }
}

fn lighting_maps((scale, shift): (i32, i32)) -> [[u8; 256]; 2] {
    let (gain, bias) = if scale == 0 {
        (-64, 255 - 2 * shift)
    } else {
        (scale + 32, shift)
    };
    let mut maps = [[0u8; 256]; 2];
    for v in 0..256 {
        let i = v as i32;
        maps[0][v] = (((gain * i + 32) >> 6) + bias).clamp(0, 255) as u8;
        let chroma = (gain * (i - 128) + 32) >> 6;
        maps[1][v] = (chroma + 128).clamp(0, 255) as u8;
    }
    maps
}
