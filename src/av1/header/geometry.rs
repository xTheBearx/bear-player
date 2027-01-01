//! Coded and rendered sizes, super-resolution and tile boundaries.
use super::*;

impl Header {
    pub(super) fn frame_size(&mut self, b: &mut Bits, s: &Sequence, given: bool) -> Option<()> {
        (self.width, self.height) = (s.width, s.height);
        if given {
            self.width = b.get(s.size_bits[0])? + 1;
            self.height = b.get(s.size_bits[1])? + 1;
        }
        self.superres(b, s)
    }
    pub(super) fn render_size(&mut self, b: &mut Bits) -> Option<()> {
        self.render = [self.upscaled, self.height];
        if b.flag()? {
            self.render = [b.get(16)? + 1, b.get(16)? + 1];
        }
        Some(())
    }
    pub(super) fn superres(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        if s.superres && b.flag()? {
            self.denom = b.get(3)? + 9;
        }
        if self.width.max(self.height) > MAX_SIZE {
            return None;
        }
        self.upscaled = self.width;
        self.width = (self.upscaled * 8 + self.denom / 2) / self.denom;
        self.mi_cols = self.width.div_ceil(8) * 2;
        self.mi_rows = self.height.div_ceil(8) * 2;
        Some(())
    }
    pub(super) fn tiles(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let shift = 4 + s.sb128 as usize;
        let cols = self.mi_cols.div_ceil(1 << shift);
        let rows = self.mi_rows.div_ceil(1 << shift);
        let widest = 4096 >> (shift + 2);
        let area = (4096 * 2304) >> (2 * (shift + 2));
        let min_cols = log2(widest, cols);
        let min_tiles = min_cols.max(log2(area, rows * cols));
        let shape = (cols, rows);
        self.tile_even = b.flag()?;
        let bits = if self.tile_even {
            self.uniform_tiles(b, shape, shift, (min_cols, min_tiles))?
        } else {
            self.explicit_tiles(b, shape, shift, (widest, min_tiles))?
        };
        if self.tile_cols.len() > 64 || self.tile_rows.len() > 64 {
            return None;
        }
        self.tile_cols.push(self.mi_cols);
        self.tile_rows.push(self.mi_rows);
        self.tile_bits = bits[0] + bits[1];
        if self.tile_bits > 0 {
            self.context_tile = b.get(self.tile_bits)?;
            self.tile_size_bytes = b.get(2)? + 1;
        }
        Some(())
    }

    fn uniform_tiles(
        &mut self,
        b: &mut Bits,
        (cols, rows): (usize, usize),
        shift: usize,
        (min_cols, min_tiles): (usize, usize),
    ) -> Option<[usize; 2]> {
        let mut bits = [0; 2];
        let mut grow = |mut k: usize, max: usize| {
            while k < max && b.flag()? {
                k += 1;
            }
            Some(k)
        };
        bits[0] = grow(min_cols, log2(1, cols.min(64)))?;
        bits[1] = grow(min_tiles.saturating_sub(bits[0]), log2(1, rows.min(64)))?;
        let starts = |n: usize, k: usize| {
            let step = n.div_ceil(1 << k);
            (0..n).step_by(step).map(|v| v << shift).collect()
        };
        self.tile_cols = starts(cols, bits[0]);
        self.tile_rows = starts(rows, bits[1]);
        Some(bits)
    }
    fn explicit_tiles(
        &mut self,
        b: &mut Bits,
        (cols, rows): (usize, usize),
        shift: usize,
        (widest, min_tiles): (usize, usize),
    ) -> Option<[usize; 2]> {
        let mut at = 0;
        let mut wide = 0;
        while at < cols {
            self.tile_cols.push(at << shift);
            let n = ns(b, (cols - at).min(widest))? + 1;
            wide = wide.max(n);
            at += n;
        }
        let area = if min_tiles > 0 {
            (rows * cols) >> (min_tiles + 1)
        } else {
            rows * cols
        };
        let tallest = (area / wide).max(1);
        at = 0;
        while at < rows {
            self.tile_rows.push(at << shift);
            at += ns(b, (rows - at).min(tallest))? + 1;
        }
        Some([log2(1, self.tile_cols.len()), log2(1, self.tile_rows.len())])
    }
}
