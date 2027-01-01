//! Palette colours and token decoding for intra prediction.

use super::*;

impl Tile<'_, '_> {
    /// Colours of the neighbouring palettes in ascending order.
    fn palette_cache(&self, plane: usize) -> ([u16; 16], usize) {
        let b = &self.b;
        let mut out = [0; 16];
        let mut n = 0;
        let mut add = |m: &Mi, colors: &[u16; 8]| {
            let k = m.palette[plane] as usize;
            out[n..n + k].copy_from_slice(&colors[..k]);
            n += k;
        };
        if let Some(m) = &self.above
            && b.row % 16 != 0
        {
            add(m, &self.t.above.colors[plane][b.col]);
        }
        if let Some(m) = &self.before {
            add(m, &self.t.left.colors[plane][b.row & 31]);
        }
        out[..n].sort_unstable();
        let mut kept = 0;
        for i in 0..n {
            if kept == 0 || out[kept - 1] != out[i] {
                out[kept] = out[i];
                kept += 1;
            }
        }
        (out, kept)
    }
    pub(super) fn palette_info(&mut self) {
        let size = self.b.mi.size as usize;
        let ctx = (MI_WIDTH_LOG2[size] + MI_HEIGHT_LOG2[size]) as usize - 2;
        if self.b.mi.mode == DC {
            let used = |m: &Option<Mi>| m.is_some_and(|m| m.palette[0] > 0) as usize;
            let c = used(&self.above) + used(&self.before);
            if self.c.sym.flag(&mut self.c.cdf.palette_y_mode[ctx][c]) {
                let n = self.c.sym.read(&mut self.c.cdf.palette_y_size[ctx]) + 2;
                self.b.mi.palette[0] = n as u8;
                self.palette_colors(0, n);
            }
        }
        if self.b.chroma && self.b.mi.uv_mode == DC {
            let c = (self.b.mi.palette[0] > 0) as usize;
            if self.c.sym.flag(&mut self.c.cdf.palette_uv_mode[c]) {
                let n = self.c.sym.read(&mut self.c.cdf.palette_uv_size[ctx]) + 2;
                self.b.mi.palette[1] = n as u8;
                self.palette_colors(1, n);
                self.palette_v(n);
            }
        }
    }
    fn cached_colors(sym: &mut Symbols, cache: &[u16], colors: &mut [u16]) -> usize {
        let mut i = 0;
        for &v in cache {
            if i == colors.len() {
                break;
            }
            if sym.bit() == 1 {
                colors[i] = v;
                i += 1;
            }
        }
        i
    }
    fn palette_colors(&mut self, plane: usize, n: usize) {
        let (cache, cached) = self.palette_cache(plane);
        let depth = self.s.depth;
        let sym = &mut self.c.sym;
        let colors = &mut self.t.colors[plane];
        let mut i = Self::cached_colors(sym, &cache[..cached], &mut colors[..n]);
        if i < n {
            colors[i] = sym.literal(depth) as u16;
            i += 1;
        }
        if i < n {
            let mut bits = depth - 3 + sym.literal(2);
            // Luma colours always differ.
            let least = 1 - plane;
            while i < n {
                let v = colors[i - 1] as usize + sym.literal(bits) + least;
                colors[i] = v.min((1 << depth) - 1) as u16;
                let range = (1 << depth) - colors[i] as usize - least;
                bits = bits.min(range.max(1).next_power_of_two().ilog2() as usize);
                i += 1;
            }
        }
        colors[..n].sort_unstable();
    }
    fn palette_v(&mut self, n: usize) {
        let depth = self.s.depth;
        let sym = &mut self.c.sym;
        let colors = &mut self.t.colors[2];
        if sym.bit() == 0 {
            for v in &mut colors[..n] {
                *v = sym.literal(depth) as u16;
            }
            return;
        }
        let bits = depth - 4 + sym.literal(2);
        let mut v = sym.literal(depth) as i32;
        colors[0] = v as u16;
        for c in &mut colors[1..n] {
            let mut d = sym.literal(bits) as i32;
            if d != 0 && sym.bit() == 1 {
                d = -d;
            }
            v = (v + d) & ((1 << depth) - 1);
            *c = v as u16;
        }
    }
    pub(super) fn palette_tokens(&mut self) {
        let [ny, nuv] = self.b.mi.palette.map(|n| n as usize);
        let b = &self.b;
        let (w, h) = (b.w4 * 4, b.h4 * 4);
        let on_w = w.min((self.h.mi_cols - b.col) * 4);
        let on_h = h.min((self.h.mi_rows - b.row) * 4);
        if ny > 0 {
            self.color_indices(0, ny, [w, h], [on_w, on_h]);
        }
        if nuv > 0 {
            let (sx, sy) = (self.s.sx, self.s.sy);
            // Chroma of a side of 4 samples is as wide as that of 8.
            let wide = if w >> sx < 4 { 2 } else { 0 };
            let high = if h >> sy < 4 { 2 } else { 0 };
            self.color_indices(
                1,
                nuv,
                [(w >> sx) + wide, (h >> sy) + high],
                [(on_w >> sx) + wide, (on_h >> sy) + high],
            );
        }
    }
    fn color_symbol(c: &mut Cursor, plane: usize, n: usize, ctx: usize) -> usize {
        let (sym, d) = (&mut c.sym, &mut c.cdf);
        macro_rules! read {
            ($ctx:expr, $($n:literal $y:ident $uv:ident)*) => {
                match n {
                    $($n => sym.read(if plane == 0 { &mut d.$y[$ctx] } else { &mut d.$uv[$ctx] }),)*
                    _ => 0,
                }
            };
        }
        read!(ctx,
                    2 palette_size_2_y_color palette_size_2_uv_color
                    3 palette_size_3_y_color palette_size_3_uv_color
                    4 palette_size_4_y_color palette_size_4_uv_color
                    5 palette_size_5_y_color palette_size_5_uv_color
                    6 palette_size_6_y_color palette_size_6_uv_color
                    7 palette_size_7_y_color palette_size_7_uv_color
                    8 palette_size_8_y_color palette_size_8_uv_color)
    }
    fn color_indices(
        &mut self,
        plane: usize,
        n: usize,
        [w, h]: [usize; 2],
        [on_w, on_h]: [usize; 2],
    ) {
        let map = &mut self.t.color_map[plane].0;
        map[0] = self.c.sym.uniform(n) as u8;
        for i in 1..on_w + on_h - 1 {
            for x in ((i + 1).saturating_sub(on_h)..=i.min(on_w - 1)).rev() {
                let y = i - x;
                let at = y * 64 + x;
                let (order, ctx) = color_context(
                    (x > 0).then(|| map[at - 1]),
                    (x > 0 && y > 0).then(|| map[at - 65]),
                    (y > 0).then(|| map[at - 64]),
                );
                let v = Self::color_symbol(self.c, plane, n, ctx);
                map[at] = order[v];
            }
        }
        for row in map.as_chunks_mut::<64>().0.iter_mut().take(on_h) {
            let last = row[on_w - 1];
            row[on_w..w].fill(last);
        }
        for y in on_h..h {
            map.copy_within((on_h - 1) * 64..(on_h - 1) * 64 + w, y * 64);
        }
    }
}
