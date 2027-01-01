//! VP6 reference interpolation, deblocking and residual reconstruction.
use super::*;

/// The reference plane and displacement of one predicted block.
struct Reference<'a> {
    plane: &'a [u8],
    size: [i32; 2],
    v: [i32; 2],
    chroma: bool,
}

impl<'a> Reference<'a> {
    fn new(old: &'a Frame, k: usize, stride: usize, vector: Vector) -> Self {
        let plane = &old.planes[k];
        Self {
            plane,
            size: [stride, plane.len() / stride].map(|v| v as i32),
            v: vector.map(i32::from),
            chroma: k > 0,
        }
    }

    fn fetch(&self, decoder: &Decoder, [x, y]: [usize; 2], limit: i32) -> [u8; 64] {
        let at = [x as i32, y as i32];
        let v = self.v;
        // Vectors count quarter samples, which are eighths in chroma.
        let unit = if self.chroma { 8 } else { 4 };
        let whole = v.map(|v| v / unit);
        let part = v.map(|v| (v & (unit - 1)) * (8 / unit));
        let mut near = [0; 12 * 16];

        let start = [0, 1].map(|i| at[i] + whole[i] - 2);
        dsp::window(self.plane, self.size, start, &mut near);
        // The edges between blocks of the reference are smoothed.
        if decoder.smooth {
            dsp::deblock(&mut near, whole.map(|v| (v & 7) as usize), limit)
        }
        // Divisions above round towards zero, but fractions count up.
        let back = [0, 1].map(|i| (part[i] != 0 && v[i] < 0) as usize);
        let start = 2 - back[0] + 16 * (2 - back[1]);

        self.interpolate(&near, start, part.map(|p| p as usize), decoder.filter)
    }

    fn interpolate(
        &self,
        near: &[u8; 192],
        start: usize,
        [x, y]: [usize; 2],
        f: Filter,
    ) -> [u8; 64] {
        let long = self.v.iter().any(|v| v.abs() > f.longest) && f.longest != 0;
        let four = match f.mode {
            _ if self.chroma || x + y == 0 => false,
            2 => !long && (f.flat == 0 || dsp::variance(&near[34..]) >= f.flat),
            n => n == 1,
        };
        let mut out = [0; 64];
        if four {
            dsp::sharp(
                &mut out,
                near,
                start,
                &FILTERS[f.set][x],
                &FILTERS[f.set][y],
            )
        } else {
            dsp::linear(&mut out, &near[start..], x as u16, y as u16)
        }
        out
    }
}

impl Blocks {
    fn add(&self, i: usize, out: &mut [u8], stride: usize, b: &mut [u8; 64]) {
        let block = &self.data[i];
        let reach = self.reach[i];
        if reach > 1 {
            dsp::inverse(b, 8, block, reach, false)
        } else if block[0] != 0 {
            dsp::shift(b, ((block[0] as i32 + 15) >> 5) as i16)
        }
        for (out, b) in out.chunks_mut(stride).zip(b.as_chunks::<8>().0) {
            out[..8].copy_from_slice(b)
        }
    }
}

impl Decoder {
    /// Predict a macroblock and add its differences.
    pub(super) fn draw(&self, now: &mut Frame, limit: i32, tile: &Macroblock) {
        let [col, row] = tile.at;
        let blocks = &tile.blocks;
        let old = [&None, &self.last, &self.golden][tile.from].as_deref();
        for (i, block) in blocks.data.iter().enumerate() {
            let k = i.saturating_sub(3);
            let stride = now.stride >> (k > 0) as usize;
            let [x, y] = match k {
                0 => [16 * col + 8 * (i & 1), 16 * row + 8 * (i >> 1)],
                _ => [8 * col, 8 * row],
            };
            let out = &mut now.planes[k][y * stride + x..];
            let reach = blocks.reach[i];
            let Some(old) = old else {
                dsp::inverse(out, stride, block, reach, true);
                continue;
            };

            let reference = Reference::new(old, k, stride, tile.vectors[i]);
            let mut b = reference.fetch(self, [x, y], limit);
            blocks.add(i, out, stride, &mut b)
        }
    }
}

#[test]
fn negative_subpixels_sample_backwards_at_each_plane_scale() {
    let decoder = Decoder::new(Form::Flash, [16, 16], &[]);
    let mut frame = Frame::new(1, 1);
    for (k, stride, expected) in [(0, 16, 12), (1, 8, 14)] {
        for (i, v) in frame.planes[k].iter_mut().enumerate() {
            *v = (8 * (i / stride + i % stride)) as u8;
        }
        let reference = Reference::new(&frame, k, stride, [-1, -1]);
        let output = reference.fetch(&decoder, [1, 1], 0);
        assert_eq!(output[0], expected);
        assert_eq!(reference.fetch(&decoder, [0, 0], 0)[0], 0);
    }
}
