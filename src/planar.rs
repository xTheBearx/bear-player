//! Decoded pictures held as planes of 16 bit samples, and their delivery.
use super::Media;
use super::color::{Chroma, Signal};
use super::pool::{Rows, Shelf, Writer};
use std::sync::Arc;

/// One colour plane. The buffer is larger than the picture so that blocks
/// crossing the right and bottom edges can be written whole.
#[derive(Clone, Default)]
pub(crate) struct Plane<D = Vec<u16>> {
    pub data: D,
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}
/// Lines of a plane, and lines in its buffer.
fn strides(w: usize, h: usize) -> (usize, usize) {
    (w.next_multiple_of(128) + 32, h.next_multiple_of(128) + 32)
}
impl Plane {
    /// Change the size, keeping the allocation. Old samples may remain.
    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        let (stride, lines) = strides(w, h);
        self.stride = stride;
        self.data.resize(stride * lines, 0);
    }
    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride..][..self.stride]
    }
    /// Samples from a position to the end of the buffer.
    pub fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride + x..]
    }
}
impl<D: AsRef<[u16]>> Plane<D> {
    #[inline(always)]
    pub fn row(&self, y: usize) -> &[u16] {
        &self.data.as_ref()[y * self.stride..][..self.stride]
    }
}
/// A plane that other threads read while it is being written.
impl Plane<Writer<u16>> {
    pub fn new(w: usize, h: usize, shelf: &Shelf<u16>) -> Self {
        let (stride, lines) = strides(w, h);
        Self {
            data: shelf.writer(stride * lines, 0),
            stride,
            w,
            h,
        }
    }
    #[inline(always)]
    pub fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        self.data.from(y * self.stride + x)
    }
    /// Finish all lines before one.
    pub fn open(&mut self, y: usize) {
        self.data.open(if y < self.h {
            y * self.stride
        } else {
            usize::MAX
        })
    }
    pub fn share(&self) -> Plane<Arc<Rows<u16>>> {
        Plane {
            data: self.data.rows().clone(),
            stride: self.stride,
            w: self.w,
            h: self.h,
        }
    }
}
impl Plane<Arc<Rows<u16>>> {
    /// The finished lines.
    #[inline(always)]
    pub fn view(&self) -> Plane<&[u16]> {
        Plane {
            data: self.data.ready(),
            stride: self.stride,
            w: self.w,
            h: self.h,
        }
    }
}
/// Queue a picture. Streams may change the picture size, while the size of
/// the media is fixed: other sizes are scaled for display.
pub(crate) fn show<D: AsRef<[u16]>>(
    m: &mut Media,
    planes: &[Plane<D>],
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
        let mut p = Plane {
            data: p.data.as_ref(),
            stride: p.stride,
            w: p.w,
            h: p.h,
        };
        if scale {
            let (fx, fy) = if i > 0 { factors } else { (1, 1) };
            let (w, h) = (m.w.div_ceil(fx), m.h.div_ceil(fy));
            scaled = resize(&p, w, h);
            p = Plane {
                data: &scaled[..],
                stride: w,
                w,
                h,
            };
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
fn resize<D: AsRef<[u16]>>(p: &Plane<D>, w: usize, h: usize) -> Vec<u16> {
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
        let (a, b) = (p.row(a), p.row(b));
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
