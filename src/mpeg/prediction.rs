//! Frame and field motion compensation, including half-sample positions.
use super::*;

pub(super) struct Prediction {
    pub at: (usize, usize),
    pub motion: Vector,
    pub lines: Lines,
}

struct Reference<'a> {
    data: &'a [u8],
    stride: usize,
    width: usize,
    height: usize,
}

impl Source<'_> {
    fn reference(&self, i: usize, field: Option<usize>) -> Reference<'_> {
        let width = self.strides[i];
        let h = self.heights[i];
        let (start, stride, height) = match field {
            None => (0, width, h),
            Some(f) => (f * width, 2 * width, h / 2),
        };
        Reference {
            data: &self.planes[i][start..],
            stride,
            width,
            height,
        }
    }
}

impl Reference<'_> {
    // Clamp each tap to the picture, including vectors from a damaged stream.
    fn extend(&self, (x, y): (i32, i32), rows: usize, copy: &mut [u8; 17 * 17]) {
        for (j, row) in copy
            .as_chunks_mut::<17>()
            .0
            .iter_mut()
            .take(rows)
            .enumerate()
        {
            let y = y.saturating_add(j as i32).clamp(0, self.height as i32 - 1) as usize;
            for (i, v) in row.iter_mut().enumerate() {
                let x = x.saturating_add(i as i32).clamp(0, self.width as i32 - 1) as usize;
                *v = self.data[y * self.stride + x];
            }
        }
    }

    fn fetch(
        &self,
        (x, y): (i32, i32),
        (bw, bh): (usize, usize),
        (out, step): (&mut [u8], usize),
        average: bool,
    ) {
        let (hx, hy) = ((x & 1) as usize, (y & 1) as usize);
        let (x, y) = (x >> 1, y >> 1);
        let inside = x >= 0
            && y >= 0
            && x as usize + bw + hx <= self.width
            && y as usize + bh + hy <= self.height;
        let mut copy = [0; 17 * 17];
        let (source, stride) = if inside {
            let start = y as usize * self.stride + x as usize;
            (&self.data[start..], self.stride)
        } else {
            self.extend((x, y), bh + hy, &mut copy);
            (&copy[..], 17)
        };
        for j in 0..bh {
            let a = &source[j * stride..][..bw + hx];
            let b = &source[(j + hy) * stride..][..bw + hx];
            let out = &mut out[j * step..][..bw];
            let mut line = [0; 16];
            interpolate((hx, hy), a, b, &mut line[..bw]);
            merge(out, &line[..bw], average);
        }
    }
}

fn interpolate(half: (usize, usize), a: &[u8], b: &[u8], line: &mut [u8]) {
    match half {
        (0, 0) => line.copy_from_slice(a),
        (1, 0) => blend(line, a, &a[1..]),
        (0, _) => blend(line, a, b),
        _ => {
            for (i, v) in line.iter_mut().enumerate() {
                let sum = a[i] as u16 + a[i + 1] as u16 + b[i] as u16 + b[i + 1] as u16;
                *v = ((sum + 2) >> 2) as u8;
            }
        }
    }
}

fn blend(out: &mut [u8], a: &[u8], b: &[u8]) {
    for ((v, &p), &q) in out.iter_mut().zip(a).zip(b) {
        *v = ((p as u16 + q as u16 + 1) >> 1) as u8;
    }
}

fn merge(out: &mut [u8], line: &[u8], average: bool) {
    if average {
        for (o, &v) in out.iter_mut().zip(line) {
            *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
        }
    } else {
        out.copy_from_slice(line)
    }
}

impl Prediction {
    /// Allow room for the remaining block and half-sample rounding.
    fn last_line(&self, field: Option<usize>) -> usize {
        let last = (self.at.1 as i64 + self.motion[1] as i64 / 2 + 24).max(0) as usize;
        if field.is_some() { 2 * last } else { last }
    }

    fn position(&self, (sx, sy): (usize, usize)) -> (i32, i32) {
        let (x, y) = self.at;
        [
            2 * (x >> sx) as i32 + self.motion[0] / (1 << sx),
            2 * (y >> sy) as i32 + self.motion[1] / (1 << sy),
        ]
        .into()
    }
}

impl Coded<'_> {
    pub(super) fn predict(
        &self,
        (source, field): (From<'_>, Option<usize>),
        prediction: Prediction,
        out: &mut Block,
        average: bool,
    ) {
        let lines = prediction.lines;
        let source = match source {
            From::Now(c) => c.source(),
            From::Old(p) => p.source(prediction.last_line(field)),
        };
        for (i, plane) in out.iter_mut().take(source.planes.len()).enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { self.s.shifts() };
            let first = if lines.step == 2 {
                lines.first
            } else {
                lines.first >> sy
            };
            source.reference(i, field).fetch(
                prediction.position((sx, sy)),
                (16 >> sx, lines.count >> sy),
                (&mut plane[16 * first..], 16 * lines.step),
                average,
            );
        }
    }
}

pub(super) fn other(v: Vector, delta: Vector, distance: i32, parity: usize) -> Vector {
    let scale = |v: i32| (v * distance + i32::from(v > 0)) >> 1;
    [
        scale(v[0]) + delta[0],
        scale(v[1]) + delta[1] + if parity == 0 { -1 } else { 1 },
    ]
}

#[test]
fn half_samples_extend_at_edges_and_preserve_field_gaps() {
    let source = Reference {
        data: &[1, 4, 9, 16],
        stride: 2,
        width: 2,
        height: 2,
    };
    let mut out = [100; 8];
    source.fetch((1, 1), (2, 2), (&mut out, 4), false);
    assert_eq!(out, [8, 10, 100, 100, 13, 16, 100, 100]);
    source.fetch((-1, -1), (2, 2), (&mut out, 4), true);
    assert_eq!(out, [5, 7, 100, 100, 9, 12, 100, 100]);
    for (position, sample) in [
        ((1, 0), 3),
        ((0, 1), 5),
        ((0, 0), 1),
        ((i32::MAX, i32::MAX), 16),
    ] {
        source.fetch(position, (1, 1), (&mut out, 4), false);
        assert_eq!(out[0], sample);
    }
}
