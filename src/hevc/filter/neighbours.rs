//! Identify contiguous runs of available taps at tile and slice boundaries.
use std::ops::Range;

// Skip taps outside the picture, slice or tile. A diagonal can reach
// a single corner even when the center of the row is unavailable.
pub(super) struct Neighbours {
    pub(super) size: (usize, usize),
    pub(super) delta: (isize, isize),
    pub(super) open: [[bool; 3]; 3],
}

fn zone(i: isize, n: usize) -> usize {
    if i < 0 {
        0
    } else if i as usize >= n {
        2
    } else {
        1
    }
}

impl Neighbours {
    fn fits(&self, x: usize, y: usize) -> bool {
        let (width, height) = self.size;
        let (ax, ay) = self.delta;
        [(-ax, -ay), (ax, ay)]
            .into_iter()
            .all(|(i, j)| self.open[zone(y as isize + j, height)][zone(x as isize + i, width)])
    }

    fn bounds(&self, y: usize) -> (usize, usize) {
        let width = self.size.0;
        if self.delta.0 == 0 {
            return (0, width);
        }
        let a = usize::from(!self.fits(0, y));
        let trim = usize::from(width > 1 && !self.fits(width - 1, y));
        (a, width - trim)
    }

    pub(super) fn ranges(&self, lines: Range<usize>, mut line: impl FnMut(usize, usize, usize)) {
        let (width, height) = self.size;
        let (ax, ay) = self.delta;
        for y in lines {
            let edge = y == 0 || y + 1 == height;
            let (a, b) = self.bounds(y);
            if (!edge || ay == 0 || self.fits(width / 2, y)) && a < b {
                line(y, a, b)
            } else if edge && ax != 0 {
                self.corners(y, (a, b), &mut line)
            }
        }
    }
    fn corners(
        &self,
        y: usize,
        (a, b): (usize, usize),
        line: &mut impl FnMut(usize, usize, usize),
    ) {
        let width = self.size.0;
        if a == 0 {
            line(y, 0, 1)
        }
        if b == width && width > 1 {
            line(y, width - 1, width)
        }
    }
}
#[test]
fn horizontal_edges_exclude_closed_neighbors() {
    let mut rows = Vec::new();
    let mut open = [[false; 3]; 3];
    open[1][1] = true;
    Neighbours {
        size: (4, 2),
        delta: (1, 0),
        open,
    }
    .ranges(0..2, |y, a, b| rows.push((y, a, b)));
    assert_eq!(rows, [(0, 1, 3), (1, 1, 3)]);
}

#[cfg(test)]
fn check_ranges(size: (usize, usize), delta: (isize, isize), mask: usize) {
    let mut open = [[false; 3]; 3];
    for (i, slot) in open.iter_mut().flatten().enumerate() {
        *slot = i == 4 || mask & (1 << i) != 0;
    }
    let area = Neighbours { size, delta, open };
    let mut actual = Vec::new();
    area.ranges(0..size.1, |y, a, b| actual.extend((a..b).map(|x| (x, y))));
    let all = (0..size.1).flat_map(|y| (0..size.0).map(move |x| (x, y)));
    let expected: Vec<_> = all.filter(|&(x, y)| area.fits(x, y)).collect();
    assert_eq!(actual, expected, "{size:?} {delta:?} {mask}");
}

#[test]
fn edge_ranges_match_individual_taps_even_at_single_pixel_corners() {
    for size in [(1, 1), (1, 4), (2, 2), (3, 2), (4, 1), (5, 5)] {
        for delta in [(1, 0), (0, 1), (1, 1), (-1, 1)] {
            for mask in 0..512 {
                check_ranges(size, delta, mask);
            }
        }
    }
}
