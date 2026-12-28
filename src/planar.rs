//! Decoded pictures held as planes of 16 bit samples, and their delivery.
use super::Media;
use super::color::{Chroma, Signal};

/// One colour plane. The buffer is larger than the picture so that blocks
/// crossing the right and bottom edges can be written whole.
#[derive(Clone, Default)]
pub(crate) struct Plane {
    pub data: Vec<u16>,
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}
impl Plane {
    /// Change the size, keeping the allocation. Old samples may remain.
    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.stride = w.next_multiple_of(128) + 32;
        self.data
            .resize(self.stride * (h.next_multiple_of(128) + 32), 0);
    }
    pub fn row(&self, y: usize) -> &[u16] {
        &self.data[y * self.stride..][..self.stride]
    }
    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride..][..self.stride]
    }
    /// Samples from a position to the end of the buffer.
    pub fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride + x..]
    }
}
/// Queue a picture. Streams may change the picture size, while the size of
/// the media is fixed: other sizes are scaled for display.
pub(crate) fn show(
    m: &mut Media,
    planes: &[Plane],
    depth: usize,
    chroma: Chroma,
    signal: Signal,
) -> Option<()> {
    let first = planes.first()?;
    m.native = Some((depth, chroma, signal));
    if m.w == 0 {
        (m.w, m.h) = (first.w, first.h);
    }
    let scale = (first.w, first.h) != (m.w, m.h) && !super::containers::native();
    let factors = match chroma {
        Chroma::Rgb => (1, 1),
        _ => chroma.factors().unwrap_or((1, 1)),
    };
    let mut out = Vec::with_capacity(m.w * m.h * 3 * if depth == 8 { 1 } else { 2 });
    for (i, p) in planes.iter().enumerate() {
        let scaled;
        let mut p = p;
        if scale {
            let (fx, fy) = if i > 0 { factors } else { (1, 1) };
            let (w, h) = (m.w.div_ceil(fx), m.h.div_ceil(fy));
            scaled = Plane {
                data: resize(p, w, h),
                stride: w,
                w,
                h,
            };
            p = &scaled;
        }
        for row in p.data.chunks(p.stride).take(p.h) {
            if depth == 8 {
                out.extend(row[..p.w].iter().map(|&v| v as u8));
            } else {
                out.extend(row[..p.w].iter().flat_map(|v| v.to_le_bytes()));
            }
        }
    }
    m.picture(&out, depth, chroma, signal)
}
/// Bilinear scaling between sample centres.
fn resize(p: &Plane, w: usize, h: usize) -> Vec<u16> {
    // Position and weight, in 1/256 samples, of the two nearest samples.
    let near = |i: usize, from: usize, to: usize| {
        let at = ((2 * i + 1) * from * 128 / to).saturating_sub(128);
        let low = (at >> 8).min(from - 1);
        (low, (low + 1).min(from - 1), (at & 255) as u32)
    };
    let columns: Vec<_> = (0..w).map(|x| near(x, p.w, w)).collect();
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (a, b, fy) = near(y, p.h, h);
        let (a, b) = (&p.data[a * p.stride..], &p.data[b * p.stride..]);
        out.extend(columns.iter().map(|&(l, r, fx)| {
            let mix = |row: &[u16]| row[l] as u32 * (256 - fx) + row[r] as u32 * fx;
            ((mix(a) * (256 - fy) + mix(b) * fy + (1 << 15)) >> 16) as u16
        }));
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resize_keeps_flat_areas_and_order() {
        let data = [10, 10, 200, 200, 10, 10, 200, 200];
        let p = Plane {
            data: data.to_vec(),
            stride: 4,
            w: 4,
            h: 2,
        };
        assert_eq!(resize(&p, 2, 1), [10, 200]);
        let big = resize(&p, 8, 4);
        assert_eq!(big.len(), 32);
        assert_eq!(&big[..3], [10, 10, 10]);
        assert_eq!(&big[5..8], [200, 200, 200]);
    }
}
