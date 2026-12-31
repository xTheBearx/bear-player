// Palette mode, H.266 7.3.11.6 and 8.4.5.3.
use super::{context::*, tree::Tree, unit::*};
type Colour = [u16; 3];
/// Colours of earlier units.
#[derive(Clone, Default)]
pub struct Predictor {
    /// For luma or all components, and for chroma with a tree of its own.
    lists: [Vec<Colour>; 2],
}
use super::cabac::Cabac;
use std::ops::Range;

struct PaletteMap {
    last: usize,
    across: usize,
    turned: bool,
    map: Vec<u8>,
    escaped: Vec<[u32; 3]>,
}
#[derive(Default)]
struct Run {
    kind: bool,
    start: usize,
    first: bool,
    index: usize,
    above: bool,
    before_above: bool,
}
impl PaletteMap {
    // Even lines run forwards and odd lines backwards.
    fn place(&self, i: usize) -> usize {
        let across = self.across;
        let (x, y) = (i % across, i / across);
        y * across + if y & 1 == 1 { across - 1 - x } else { x }
    }
    fn decode(&mut self, worker: &mut Worker, tree: Tree, parts: Range<usize>) -> Option<()> {
        let mut state = Run {
            first: true,
            ..Run::default()
        };
        let count = self.map.len();
        for from in (0..count).step_by(16) {
            let to = (from + 16).min(count);
            let runs = self.runs(&mut worker.c, &mut state, from..to);
            self.indices(&mut worker.c, &mut state, from..to, &runs)?;
            if !self.escaped.is_empty() {
                self.escapes(worker, tree, parts.clone(), from..to)?;
            }
        }
        Some(())
    }
    fn runs(&self, c: &mut Cabac, state: &mut Run, range: Range<usize>) -> [(bool, bool); 16] {
        let (from, to) = (range.start, range.end);
        // For every sample: continues the run, and copies the last line.
        let mut runs = [(false, false); 16];
        for i in from..to {
            let mut copy = false;
            if self.last > 0 && i > 0 {
                let distance = (i - state.start - 1).min(4);
                let context = if state.kind {
                    [5, 6, 6, 7, 7][distance]
                } else {
                    distance
                };
                copy = c.bin(RUN_COPY + context)
            }
            if self.last > 0 && !copy {
                state.above = i >= self.across && !state.above && c.bin(COPY_ABOVE);
                state.kind = state.above;
                state.start = i
            }
            runs[i - from] = (copy, state.above)
        }
        runs
    }
    fn omitted(
        &self,
        state: &Run,
        (i, from, at): (usize, usize, usize),
        runs: &[(bool, bool); 16],
    ) -> usize {
        // The same colour would have continued the last run.
        let before = self.place(i - 1);
        let was_above = if i > from {
            runs[i - from - 1].1
        } else {
            state.before_above
        };
        let taken = if was_above {
            at.checked_sub(self.across).map_or(u8::MAX, |a| self.map[a])
        } else {
            self.map[before]
        };
        taken as usize
    }

    fn next_index(&self, c: &mut Cabac, state: &mut Run) {
        let range = self.last - !state.first as usize;
        state.index = if range > 0 { c.truncated(range) } else { 0 };
        state.first = false;
    }
    fn indices(
        &mut self,
        c: &mut Cabac,
        state: &mut Run,
        range: Range<usize>,
        runs: &[(bool, bool); 16],
    ) -> Option<()> {
        let (from, to) = (range.start, range.end);
        for i in from..to {
            let at = self.place(i);
            let (copy, above) = runs[i - from];
            if above {
                self.map[at] = self.map[at - self.across];
                continue;
            }
            if self.last > 0 && !copy {
                self.next_index(c, state);
                if i > 0 {
                    let taken = self.omitted(state, (i, from, at), runs);
                    state.index += (state.index >= taken) as usize;
                }
                if state.index > self.last {
                    return None;
                }
            }
            self.map[at] = state.index as u8
        }
        state.before_above = runs[to - from - 1].1;
        Some(())
    }
    fn escapes(
        &mut self,
        worker: &mut Worker,
        tree: Tree,
        parts: Range<usize>,
        range: Range<usize>,
    ) -> Option<()> {
        let (dx, dy) = (worker.dx, worker.dy);
        for c in parts {
            for i in range.clone() {
                let at = self.place(i);
                let (x, y) = if self.turned {
                    (at / self.across, at % self.across)
                } else {
                    (at % self.across, at / self.across)
                };
                let there = tree != Tree::Single
                    || c == 0
                    || x & ((1 << dx) - 1) == 0 && y & ((1 << dy) - 1) == 0;
                if there && self.map[at] as usize == self.last {
                    self.escaped[at][c] = worker.c.golomb(5)?.min(1 << 16) as u32
                }
            }
        }
        Some(())
    }
}

fn retain_colours(colours: &mut Vec<Colour>, list: Vec<Colour>, used: Vec<bool>, room: usize) {
    for (v, used) in list.into_iter().zip(used) {
        if !used && colours.len() < room {
            colours.push(v)
        }
    }
}
impl Worker<'_> {
    fn palette_size(&self, u: &Cu) -> (usize, usize) {
        let chroma = u.tree == Tree::Chroma;
        let (dx, dy) = (self.dx, self.dy);
        if chroma {
            (u.w >> dx, u.h >> dy)
        } else {
            (u.w, u.h)
        }
    }
    fn palette_map(&mut self, u: &Cu, count: usize) -> Option<PaletteMap> {
        let tree = u.tree;
        let escapes = count == 0 || self.c.bypass();
        let last = count + escapes as usize - 1;
        let turned = last > 0 && self.c.bin(TRANSPOSE);
        if escapes {
            self.escape_quantizers(tree)?;
        }
        let (w, h) = self.palette_size(u);
        // Work on lines in scanning direction.
        let across = if turned { h } else { w };
        let palette = PaletteMap {
            last,
            turned,
            across,
            map: vec![0; w * h],
            escaped: vec![[0; 3]; if escapes { w * h } else { 0 }],
        };
        Some(palette)
    }
    fn palette_parts(&self, tree: Tree) -> Range<usize> {
        match tree {
            Tree::Single => 0..self.s.planes(),
            Tree::Luma => 0..1,
            Tree::Chroma => 1..3,
        }
    }
    pub fn palette_unit(&mut self, u: &mut Cu) -> Option<()> {
        let (tree, chroma) = (u.tree, u.tree == Tree::Chroma);
        // Luma and chroma share colours unless the whole slice has two trees.
        let shared = tree != Tree::Single && !self.dual();
        let parts = self.palette_parts(tree);
        let most = if tree == Tree::Single { 31 } else { 15 };
        let list = std::mem::take(&mut self.state.palette.lists[(chroma && !shared) as usize]);
        let (mut colours, used) = self.palette_colours(&list, most, parts.clone())?;
        let mut palette = self.palette_map(u, colours.len())?;
        palette.decode(self, tree, parts.clone())?;
        self.no_residuals(u);
        self.finish_unit(u);
        self.cover(u);
        for c in parts {
            self.paint_colour(u, c, &palette, &colours);
        }
        // Colours that were not used again stay behind the new ones.
        let room = if tree == Tree::Single || shared {
            63
        } else {
            31
        };
        retain_colours(&mut colours, list, used, room);
        if !self.dual() {
            self.state.palette.lists[1] = vec![]
        }
        self.state.palette.lists[(chroma && !shared) as usize] = colours;
        Some(())
    }

    fn reuse_colours(&mut self, list: &[Colour], most: usize) -> Option<(Vec<Colour>, Vec<bool>)> {
        let mut used = vec![false; list.len()];
        let mut colours: Vec<Colour> = Vec::with_capacity(64);
        let mut i = 0;
        while i < list.len() && colours.len() < most {
            let run = self.c.golomb(0)?;
            if run == 1 {
                break;
            }
            i += run.saturating_sub(1);
            *used.get_mut(i)? = true;
            colours.push(list[i]);
            i += 1
        }
        Some((colours, used))
    }
    fn palette_colours(
        &mut self,
        list: &[Colour],
        most: usize,
        parts: Range<usize>,
    ) -> Option<(Vec<Colour>, Vec<bool>)> {
        let depth = self.s.depth;
        let (mut colours, used) = self.reuse_colours(list, most)?;
        let reused = colours.len();
        if reused < most {
            let more = self.c.golomb(0)?;
            if reused + more > most {
                return None;
            }
            colours.resize(reused + more, [1 << (depth - 1); 3])
        }
        for c in parts {
            for v in &mut colours[reused..] {
                v[c] = self.c.raw(depth) as u16
            }
        }
        Some((colours, used))
    }
    fn escape_quantizers(&mut self, tree: Tree) -> Option<()> {
        let chroma = tree == Tree::Chroma;
        if !chroma && self.p.qp_delta && !self.state.delta_known {
            self.quantiser()?
        }
        if tree != Tree::Luma && self.sh.chroma_qp && !self.state.chroma_known {
            self.chroma_quantiser()
        }
        Some(())
    }
    fn escape_scale(&self, u: &Cu, c: usize) -> u64 {
        let quantiser = if c == 0 {
            u.unit.qp
        } else {
            u.unit.chroma[c - 1]
        } as i32
            + self.s.low();
        let q = quantiser.max(self.s.min_skip_qp) as usize;
        [40u64, 45, 51, 57, 64, 72][q % 6] << (q / 6)
    }
    fn paint_colour(&mut self, u: &Cu, c: usize, palette: &PaletteMap, colours: &[Colour]) {
        let chroma = u.tree == Tree::Chroma;
        let depth = self.s.depth;
        let (dx, dy) = (self.dx, self.dy);
        let (w, h) = self.palette_size(u);
        let (sx, sy) = if c > 0 && !chroma { (dx, dy) } else { (0, 0) };
        let scale = self.escape_scale(u, c);
        let top = (1u64 << depth) - 1;
        let p = &mut self.pic.planes[c];
        let (px, py) = if c > 0 {
            (u.x >> dx, u.y >> dy)
        } else {
            (u.x, u.y)
        };
        for y in 0..h >> sy {
            let row = &mut p.data[(py + y) * p.stride + px..][..w >> sx];
            for (x, v) in row.iter_mut().enumerate() {
                let (x, y) = (x << sx, y << sy);
                let at = palette.index(x, y);
                let i = palette.map[at] as usize;
                *v = match colours.get(i) {
                    Some(colour) => colour[c],
                    None => ((palette.escaped[at][c] as u64 * scale + 32) >> 6).min(top) as u16,
                }
            }
        }
    }
}

impl PaletteMap {
    fn index(&self, x: usize, y: usize) -> usize {
        let (turned, across) = (self.turned, self.across);
        if turned {
            x * across + y
        } else {
            y * across + x
        }
    }
}
#[test]
fn predictor_keeps_unused_colours_in_original_order_until_full() {
    let mut colours = vec![[4; 3], [1; 3]];
    retain_colours(
        &mut colours,
        vec![[1; 3], [2; 3], [3; 3]],
        vec![true, false, false],
        3,
    );
    assert_eq!(colours, [[4; 3], [1; 3], [2; 3]]);
}
