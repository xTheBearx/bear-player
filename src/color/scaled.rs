//! Convert only the YUV samples visible in a software texture.
use super::*;

struct Samples<'a> {
    width: usize,
    y: &'a [u8],
    u: &'a [u8],
    v: &'a [u8],
}

impl<'a> Samples<'a> {
    fn read(picture: &'a [u8], (w, h): (usize, usize)) -> Option<Self> {
        if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
            return None;
        }
        let n = w.checked_mul(h)?;
        let (y, rest) = picture.split_at_checked(n)?;
        let (u, v) = rest.get(..n / 2)?.split_at(n / 4);
        Some(Self { width: w, y, u, v })
    }

    fn write(
        &self,
        (columns, lines): (&[usize], &[usize]),
        out: &mut [u8],
        pitch: usize,
        pixel: impl Fn(u8, u8, u8) -> [u8; 3],
    ) {
        let w = self.width;
        for (&line, row) in lines.iter().zip(out.chunks_mut(pitch)) {
            let yy = &self.y[line * w..][..w];
            let at = line / 2 * (w / 2);
            let uu = &self.u[at..][..w / 2];
            let vv = &self.v[at..][..w / 2];
            for (&x, dst) in columns.iter().zip(row.as_chunks_mut::<3>().0) {
                *dst = pixel(yy[x], uu[x / 2], vv[x / 2]);
            }
        }
    }
}

impl Planes {
    /// Write one RGB24 pixel per pair of source column and row coordinates.
    /// Only ordinary 8-bit 4:2:0 pictures are supported. Row padding is
    /// untouched. Invalid storage or coordinates leave the destination intact.
    pub fn sampled_rgb(
        self,
        picture: &[u8],
        size: (usize, usize),
        positions: (&[usize], &[usize]),
        (out, pitch): (&mut [u8], usize),
    ) -> Option<()> {
        let basic = self.basic()?;
        let src = Samples::read(picture, size)?;
        let width = positions.0.len().checked_mul(3)?;
        let last = positions.1.len().checked_sub(1)?.checked_mul(pitch)?;
        if width == 0 || width > pitch || last.checked_add(width)? > out.len() {
            return None;
        }
        if positions.0.iter().any(|&x| x >= size.0) || positions.1.iter().any(|&y| y >= size.1) {
            return None;
        }
        if basic == Basic::Standard {
            src.write(positions, out, pitch, rows::pixel);
        } else {
            let m = self.signal.mixing(8);
            src.write(positions, out, pitch, |y, u, v| {
                let y = (y as f32 - m.black) * m.gain;
                let (u, v) = (u as f32 - m.half, v as f32 - m.half);
                m.weights
                    .map(|[a, b]| conversion::display_byte(y + a * u + b * v))
            });
        }
        Some(())
    }
}

#[test]
fn sampled_rgb_matches_full_conversion_at_chroma_edges() {
    let (w, h) = (34, 12);
    let sample = |i| (i * 131 + i / 3) as u8;
    let data: Vec<_> = (0..w * h * 3 / 2).map(sample).collect();
    let xs = [0, 1, 2, 5, 16, 17, 28, 32, 33];
    let ys = [0, 1, 2, 4, 11];
    let pitch = 32;
    for (matrix, full) in [(6, false), (1, false), (6, true)] {
        let signal = Signal {
            matrix,
            full,
            ..Signal::default()
        };
        let planes = Planes::new(8, Chroma::C420, signal, (w, h));
        let rgb = planes.rgb(&data, w, h).unwrap();
        let mut out = vec![77; pitch * ys.len()];
        let mut expected = out.clone();
        for (j, y) in ys.iter().enumerate() {
            for (i, x) in xs.iter().enumerate() {
                let src = 3 * (y * w + x);
                let dst = j * pitch + 3 * i;
                expected[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
            }
        }
        planes
            .sampled_rgb(&data, (w, h), (&xs, &ys), (&mut out, pitch))
            .unwrap();
        assert_eq!(out, expected);
    }
}

#[test]
fn sampled_rgb_rejects_invalid_geometry_before_writing() {
    let size = (4, 2);
    let planes = Planes::new(8, Chroma::C420, Signal::default(), size);
    let data = [0; 12];
    let mut out = [77; 14];
    let points: (&[usize], &[usize]) = (&[0, 3], &[0, 1]);
    let mut invalid = |source: &[u8], dimensions, xy, pitch| {
        assert!(
            planes
                .sampled_rgb(source, dimensions, xy, (&mut out, pitch))
                .is_none()
        );
        assert_eq!(out, [77; 14]);
    };
    invalid(&data[..11], size, points, 8);
    invalid(&data, (3, 2), points, 8);
    invalid(&data, (usize::MAX - 1, 2), points, 8);
    invalid(&data, size, (&[0, 4], &[0, 1]), 8);
    invalid(&data, size, (&[0, 3], &[0, 2]), 8);
    invalid(&data, size, (&[], &[]), 0);
    for pitch in [0, 5, 9, usize::MAX] {
        invalid(&data, size, points, pitch);
    }
    planes
        .sampled_rgb(&data, size, points, (&mut out, 8))
        .unwrap();
    assert_eq!(&out[6..8], &[77; 2]);
}
