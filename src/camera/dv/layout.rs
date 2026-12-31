//! Place DV macroblocks and interleave field and chroma samples.
use super::*;

struct Position {
    channel: usize,
    sequence: usize,
    slot: usize,
}
impl Position {
    fn wide(&self, m: usize, turn: usize, part: usize) -> (usize, usize) {
        let Self {
            channel,
            sequence,
            slot,
        } = *self;
        let n = (channel * 11 + sequence) * 27 + slot;
        let (x, y) = if channel == 0 && sequence == 11 {
            // The first and the last lines are treated apart.
            match m * 27 + slot {
                x if x < 90 => (x, 0),
                x => ((x - 90) * 2, 67),
            }
        } else {
            let row = (4 * channel + n + turn) % 11;
            let k = n / 11 % 27;
            (
                part * 18 + channel % 2 * 9 + k % 9,
                (row * 3 + k / 9) * 2 + channel / 2 + 1,
            )
        };
        (2 * x, 2 * y)
    }

    fn hd(&self, turn: usize, part: usize) -> (usize, usize) {
        let Self {
            channel,
            sequence,
            slot,
        } = *self;
        let n = (channel * 10 + sequence) * 27 + slot;
        let row = (4 * channel + sequence / 5 + 2 * n + turn) % 10;
        let k = n / 5 % 27;
        let mut x = part * 18 + channel % 2 * 9 + k % 9;
        let mut y = (row * 3 + k / 9) * 2 + channel / 2 + 4;
        if x >= 80 {
            // What stands out at the right fills the first four and
            // the last four rows, ten at a time.
            let i = y - 4;
            (x, y) = match i {
                0..32 => (i / 4 * 10 + x - 80, i % 4),
                32..56 => ((i - 32) / 3 * 10 + x - 80, 64 + (i - 32) % 3),
                _ => ((i - 56) * 20 + (x - 80) * 2, 67),
            }
        }
        (2 * x, 2 * y)
    }

    fn progressive(&self, turn: usize, part: usize) -> (usize, usize) {
        let Self {
            channel,
            sequence,
            slot,
        } = *self;
        let n = (channel * 10 + sequence) * 27 + slot;
        let row = (4 * channel + sequence / 5 + 2 * n + turn) % 10;
        let k = n / 5 % 27 + row % 2 * 3;
        let x = part * 12 + k % 6 + channel % 2 * 6;
        let y = (row * 9).div_ceil(2) - usize::from(row % 4 == 1 || row % 4 == 3) + k / 6;
        (2 * x, 2 * (y + channel / 2 * 45))
    }
}
/// Down and up again.
fn fold(k: usize, n: usize) -> usize {
    let k = k % (2 * n);
    if k < n { k } else { 2 * n - 1 - k }
}

fn narrow(slot: usize, m: usize, row: usize) -> (usize, usize) {
    let k = slot + if m == 1 || m == 2 { 3 } else { 0 };
    let x = [9, 4, 13, 0, 18][m] + k / 6;
    let mut y = fold(k, 6) + row * 6;
    if x > 21 {
        // The last column is half as wide and twice as high.
        y = y * 2 - row * 6
    }
    (4 * x, y)
}
/// Where the five macroblocks of a segment stand, in units of eight samples.
fn places(s: System, channel: usize, sequence: usize, slot: usize) -> [(usize, usize); 5] {
    const TURN: [usize; 5] = [2, 6, 8, 0, 4];
    let at = Position {
        channel,
        sequence,
        slot,
    };
    std::array::from_fn(|m| {
        let turn = TURN[m];
        // Macroblocks are spread over the width in this order.
        let part = [2, 1, 3, 0, 4][m];
        let row = (sequence + turn) % s.sequences();
        match (s.w, s.chroma) {
            (1440, _) => at.wide(m, turn, part),
            (1280, _) => at.hd(turn, part),
            (960, _) => at.progressive(turn, part),
            (_, Chroma::C422) => {
                let y = fold(slot, 3) + (2 * row + channel) * 3;
                (2 * (part * 9 + slot / 3), y)
            }
            (_, Chroma::C420) => (2 * (part * 9 + slot / 3), 2 * (fold(slot, 3) + row * 3)),
            _ => narrow(slot, m, row),
        }
    })
}
/// Number of the first block of every segment that holds pictures, with the
/// places of its macroblocks.
pub(super) fn segments(s: System) -> Vec<(usize, [(usize, usize); 5])> {
    let mut out = vec![];
    for channel in 0..s.channels {
        for sequence in 0..s.sequences() {
            if s.w == 1440 && channel > 0 && sequence == 11 || s.h == 720 && s.fifty && sequence > 9
            {
                continue;
            }
            for slot in 0..27 {
                // Every 15 blocks of video follow one of sound.
                let block = (channel * s.sequences() + sequence) * 150 + 7 + slot * 5 + slot / 3;
                out.push((block, places(s, channel, sequence, slot)))
            }
        }
    }
    out
}
/// Copy lines of a block to every `step` lines of a plane.
pub(super) struct Canvas<'a> {
    pub(super) planes: [&'a mut [u8]; 3],
    pub(super) strides: [usize; 3],
}
impl Canvas<'_> {
    fn put(&mut self, plane: usize, (x, y): (usize, usize), step: usize, block: &[[u8; 8]]) {
        let stride = self.strides[plane];
        for (i, line) in block.iter().enumerate() {
            let at = (y + i * step) * stride + x;
            if let Some(o) = self.planes[plane].get_mut(at..at + 8) {
                o.copy_from_slice(line)
            }
        }
    }
    pub(super) fn macroblock(
        &mut self,
        s: System,
        (x, y): (usize, usize),
        b: &[[u8; 64]],
        fields: bool,
    ) {
        if s.high() {
            self.hd_block((x, y), b, fields);
            return;
        }
        let square = s.chroma == Chroma::C420 || s.chroma == Chroma::C411 && x >= 88;
        self.luma(s, (x * 8, y * 8), b, square);
        self.colour(s, (x * 8, y * 8), b, square)
    }
    fn luma(&mut self, s: System, (px, py): (usize, usize), b: &[[u8; 64]], square: bool) {
        let line = |i: usize| b[i].as_chunks::<8>().0;
        for i in 0..4 {
            if s.chroma == Chroma::C422 {
                if i % 2 == 0 {
                    self.put(0, (px + i * 4, py), 1, line(i))
                }
            } else if square {
                self.put(0, (px + i % 2 * 8, py + i / 2 * 8), 1, line(i))
            } else {
                self.put(0, (px + i * 8, py), 1, line(i))
            }
        }
    }
    fn colour(&mut self, s: System, (px, py): (usize, usize), b: &[[u8; 64]], square: bool) {
        let line = |i: usize| b[i].as_chunks::<8>().0;
        let colour = s.blocks() - 4;
        for i in 0..colour {
            let (plane, block) = (2 - i, line(4 + i));
            match s.chroma {
                Chroma::C420 => self.put(plane, (px / 2, py / 2), 1, block),
                Chroma::C422 => self.put(plane, (px / 2, py), 1, block),
                _ if !square => self.put(plane, (px / 4, py), 1, block),

                _ => self.right_half(plane, (px, py), block),
            }
        }
    }
    fn right_half(&mut self, plane: usize, (px, py): (usize, usize), block: &[[u8; 8]]) {
        // The right half continues below the left one.
        let stride = self.strides[plane];
        for (k, line) in block.iter().enumerate() {
            for (half, v) in line.as_chunks::<4>().0.iter().enumerate() {
                let at = (py + half * 8 + k) * stride + px / 4;
                if let Some(o) = self.planes[plane].get_mut(at..at + 4) {
                    o.copy_from_slice(v)
                }
            }
        }
    }

    fn hd_block(&mut self, (x, y): (usize, usize), b: &[[u8; 64]], fields: bool) {
        let line = |i: usize| b[i].as_chunks::<8>().0;

        let (down, step) = if fields { (1, 2) } else { (8, 1) };
        let (px, py) = (x * 8, y * 8);
        // Red comes before blue.
        for (plane, first, width) in [(0, 0, 2), (2, 4, 1), (1, 6, 1)] {
            let px = if plane > 0 { px / 2 } else { px };
            for i in 0..2 * width {
                let (column, half) = (i % width * 8, i / width);
                let block = line(first + i);
                let at = (px + column, py);
                if y != 134 {
                    self.put(plane, (at.0, at.1 + half * down), step, block)
                } else if !fields {
                    // The last row has eight lines and twice the width.
                    self.put(plane, (at.0 + half * width * 8, at.1), 1, block)
                } else {
                    let (left, right) = block.split_at(4);
                    self.put(plane, (at.0, at.1 + half), 2, left);
                    self.put(plane, (at.0 + width * 8, at.1 + half), 2, right)
                }
            }
        }
    }
}
