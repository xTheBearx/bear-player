//! Reduce oversized JPEGs inside the block decoder before storing samples.

use super::{Component, Decoder, Frame, Media, Picture, idct};
use crate::binary::LIMIT;

pub(crate) fn photo(m: &mut Media, data: &[u8]) -> Option<Picture> {
    let mut decoder = Decoder::new();
    decoder.target = super::Target::Preview;
    let (mut frame, _) = decoder.image(data, 0)?;
    if frame.scale != 0 {
        let (w, h) = (frame.w, frame.h);
        m.photos.source = Some(if decoder.orientation >= 5 {
            (h, w)
        } else {
            (w, h)
        });
    }
    frame.finish();
    Some(frame.picture(&decoder))
}

impl Frame {
    pub(super) fn output_size(&self) -> (usize, usize) {
        if let Some(window) = self.window {
            return window.size;
        }
        let step = 1 << self.scale;
        (self.w.div_ceil(step), self.h.div_ceil(step))
    }

    fn choose_scale(&mut self, preview: bool) -> Option<()> {
        let pixels = self.w * self.h;
        if !preview {
            return (pixels * 3 <= LIMIT).then_some(());
        }
        if pixels > 1 << 28 {
            return None;
        }
        let stride = if self.depth > 8 { 12 } else { 4 };
        let side = self.w.max(self.h);
        if side > 8192 || pixels * stride > LIMIT {
            // Aim for a 4K preview. The most extreme aspect ratios still
            // fit within the worker's 8192 pixel limit at 1/8 resolution.
            self.scale = (1..=3).find(|s| side <= (4096 << s)).unwrap_or(3);
        }
        Some(())
    }

    pub(super) fn allocate(&mut self, decoder: &Decoder) -> Option<()> {
        use super::{Target::*, region::Window};
        match decoder.target {
            Full => self.choose_scale(false)?,
            Preview => self.choose_scale(true)?,
            Region(rect) => {
                self.choose_scale(true)?;
                self.scale = 0;
                let turn = decoder.orientation;
                self.window = Some(Window::new(self, turn, rect)?);
            }
        }
        self.planes()
    }

    fn planes(&mut self) -> Option<()> {
        let mut budget = LIMIT;
        for c in &mut self.parts {
            c.scale = self.scale;
            c.row = self.w.div_ceil(8 * self.x) * c.x;
            let rows = self.h.div_ceil(8 * self.y) * c.y;
            c.size = (
                (self.w * c.x).div_ceil(8 * self.x),
                (self.h * c.y).div_ceil(8 * self.y),
            );
            let blocks = c.row * rows;
            let n = c.tile(self.window, rows);
            let samples = n * (8usize >> self.scale).pow(2);
            if self.progressive {
                // Progressive scans revisit all coefficients. Never grant
                // a large preview an unbounded full-resolution workspace.
                budget = budget.checked_sub(128 * blocks)?;
                c.coefficients = vec![0; 64 * blocks];
            }
            c.samples = if self.depth == 8 {
                vec![128; samples]
            } else {
                [0, 8].repeat(samples)
            };
        }
        Some(())
    }
}

impl Component {
    pub(super) fn small(&mut self, a: &mut [i32; 64], at: usize, bits: usize) {
        let bytes = if bits == 8 {
            idct::inverse(a);
            1
        } else {
            idct::inverse_wide(a);
            2
        };
        let side = 8 >> self.scale;
        let stride = side * self.row * bytes;
        let start = (at / self.row * stride + at % self.row * bytes) * side;
        let rows = self.samples[start..].chunks_mut(stride).take(side);
        let step = 1 << self.scale;
        let max = (1 << bits) - 1;
        for (y, row) in rows.enumerate() {
            for x in 0..side {
                let i = (8 * y + x) * step;
                let v = average(&a[i..], step, max);
                let dst = &mut row[x * bytes..][..bytes];
                dst.copy_from_slice(&v.to_le_bytes()[..bytes]);
            }
        }
    }
}

fn average(samples: &[i32], step: usize, max: i32) -> u16 {
    let mut sum = 0;
    for row in samples.chunks(8).take(step) {
        for &v in &row[..step] {
            sum += v.clamp(0, max);
        }
    }
    let count = (step * step) as i32;
    ((sum + count / 2) / count) as u16
}

pub(super) fn wide<'a, I>(a: &mut [i32; 64], rows: I)
where
    I: Iterator<Item = &'a mut [u8]>,
{
    idct::inverse_wide(a);
    for (row, a) in rows.zip(a.as_chunks::<8>().0) {
        for (v, &a) in row.as_chunks_mut::<2>().0.iter_mut().zip(a) {
            *v = (a.clamp(0, 4095) as u16).to_le_bytes()
        }
    }
}

#[test]
fn phone_photo_sizes_require_only_bounded_display_planes() {
    for (w, h, depth, scale) in [
        (8000, 6000, 8, 0),
        (8000, 6000, 12, 1),
        (11520, 8640, 8, 2),
        (16320, 12240, 8, 2),
        (65535, 8, 12, 3),
    ] {
        let mut frame = Frame {
            w,
            h,
            depth,
            ..Frame::default()
        };
        frame.choose_scale(true).unwrap();
        assert_eq!(frame.scale, scale);
        let (w, h) = frame.output_size();
        assert!(w.max(h) <= 8192);
        let stride = if depth > 8 { 12 } else { 4 };
        assert!(w * h * stride <= LIMIT);
    }
    let mut huge = Frame {
        w: 65535,
        h: 65535,
        ..Frame::default()
    };
    assert!(huge.choose_scale(true).is_none());
}
