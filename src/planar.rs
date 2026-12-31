//! Decoded pictures held as planes of 16 bit samples, and their delivery.
use super::Media;
use super::color::{Chroma, Signal, TAG, parallel};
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
    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride..][..self.stride]
    }
}
impl<D: AsRef<[u16]>> Plane<D> {
    #[inline(always)]
    pub fn row(&self, y: usize) -> &[u16] {
        &self.data.as_ref()[y * self.stride..][..self.stride]
    }
}
impl Plane<&mut [u16]> {
    #[inline(always)]
    pub fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride + x..]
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
    /// The lines which are not finished.
    pub fn rest(&mut self) -> Plane<&mut [u16]> {
        Plane {
            data: self.data.tail().0,
            stride: self.stride,
            w: self.w,
            h: self.h,
        }
    }
    pub fn share(&self) -> Plane<Arc<Rows<u16>>> {
        self.with_data(self.data.rows().clone())
    }
}
impl Plane<Arc<Rows<u16>>> {
    /// The finished lines.
    #[inline(always)]
    pub fn view(&self) -> Plane<&[u16]> {
        self.with_data(self.data.ready())
    }
}
impl<D> Plane<D> {
    fn with_data<T>(&self, data: T) -> Plane<T> {
        Plane {
            data,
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
    (depth, chroma): (usize, Chroma),
    signal: Signal,
) -> Option<()> {
    let first = planes.first()?;
    m.native = Some((depth, chroma, signal));
    if m.w == 0 {
        (m.w, m.h) = (first.w, first.h);
    }
    let source = (first.w, first.h);
    let scale = source != (m.w, m.h) && !super::containers::native();
    let factors = chroma.factors().unwrap_or((1, 1));
    let size = if scale { (m.w, m.h) } else { source };
    let mut out = packed(chroma, depth, size);
    let mut tail = out.as_mut_slice();
    for (i, p) in planes.iter().enumerate() {
        let target = scale.then(|| {
            let (fx, fy) = if i > 0 { factors } else { (1, 1) };
            (m.w.div_ceil(fx), m.h.div_ceil(fy))
        });
        tail = p.write_sized(tail, depth, target)?;
    }
    tail.is_empty().then_some(())?;
    m.picture_sized(out.into(), (depth, chroma), signal, (m.w, m.h))
}

impl<D: AsRef<[u16]>> Plane<D> {
    fn write_sized<'a>(
        &self,
        tail: &'a mut [u8],
        depth: usize,
        target: Option<(usize, usize)>,
    ) -> Tail<'a> {
        let scaled;
        let mut p = self.with_data(self.data.as_ref());
        if let Some((w, h)) = target {
            scaled = resize(&p, w, h);
            p = Plane {
                data: &scaled[..],
                stride: w,
                w,
                h,
            };
        }
        p.write(tail, depth)
    }
}
/// Allocate exactly the decoded planes, plus room for the renderer tag.
pub(crate) fn packed(c: Chroma, depth: usize, size: (usize, usize)) -> Vec<u8> {
    let (w, h) = size;
    let size = c.samples(w, h) * if depth == 8 { 1 } else { 2 };
    let mut out = vec![0; size + TAG];
    out.truncate(size);
    out
}

type Tail<'a> = Option<&'a mut [u8]>;

impl Plane<&[u16]> {
    /// Pack only visible samples. The start of a plane may be cropped.
    pub(crate) fn write<'a>(&self, out: &'a mut [u8], bits: usize) -> Tail<'a> {
        if self.w == 0 || self.h == 0 || self.w > self.stride {
            return None;
        }
        let last = self.stride.checked_mul(self.h - 1)?;
        self.data.get(last..)?.get(..self.w)?;
        let bytes = if bits == 8 { 1 } else { 2 };
        let pitch = self.w.checked_mul(bytes)?;
        let len = pitch.checked_mul(self.h)?;
        let (dest, tail) = out.split_at_mut_checked(len)?;
        let jobs = parallel::workers(self.w * self.h);
        parallel::bands(dest, pitch, jobs, |first, block| {
            self.pack(first, block, pitch);
        });
        Some(tail)
    }

    fn pack(&self, first: usize, block: &mut [u8], pitch: usize) {
        for (i, row) in block.chunks_exact_mut(pitch).enumerate() {
            let from = (first + i) * self.stride;
            let src = &self.data[from..][..self.w];
            if pitch == self.w {
                for (byte, word) in row.iter_mut().zip(src) {
                    *byte = *word as u8;
                }
            } else {
                let words = row.as_chunks_mut::<2>().0;
                for (pair, word) in words.iter_mut().zip(src) {
                    *pair = word.to_le_bytes();
                }
            }
        }
    }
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

#[test]
fn packing_keeps_visible_samples_and_leaves_room_for_a_tag() {
    let original = [31, 511, 0, 0, 2, 513];
    let cropped = Plane {
        data: &original[..],
        w: 2,
        h: 2,
        stride: 4,
    };
    let mut words = packed(Chroma::Mono, 10, (2, 2));
    assert!(cropped.write(&mut words, 10).unwrap().is_empty());
    assert_eq!(words, [31, 0, 255, 1, 2, 0, 1, 2]);
    assert!(words.capacity() >= words.len() + TAG);
    let mut bytes = [9; 5];
    assert_eq!(cropped.write(&mut bytes, 8).unwrap(), [9]);
    assert_eq!(bytes, [31, 255, 2, 1, 9]);
    assert!(cropped.write(&mut bytes[..3], 8).is_none());
    let truncated = Plane {
        data: &original[..5],
        ..cropped
    };
    assert!(truncated.write(&mut bytes, 8).is_none());
}
