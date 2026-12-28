// Palette mode, H.266 7.3.11.6 and 8.4.5.3.
use super::{context::*, tree::Tree, unit::*, *};
type Colour = [u16; 3];
/// Colours of earlier units.
#[derive(Clone, Default)]
pub struct Predictor {
    /// For luma or all components, and for chroma with a tree of its own.
    lists: [Vec<Colour>; 2],
}
impl Worker<'_> {
    pub fn palette_unit(&mut self, u: &mut Cu) -> Option<()> {
        let depth = self.s.depth;
        let (tree, chroma) = (u.tree, u.tree == Tree::Chroma);
        // Luma and chroma share colours unless the whole slice has two trees.
        let shared = tree != Tree::Single && !self.dual();
        let parts = match tree {
            Tree::Single => 0..self.s.planes(),
            Tree::Luma => 0..1,
            Tree::Chroma => 1..3,
        };
        let most = if tree == Tree::Single { 31 } else { 15 };
        let list = std::mem::take(&mut self.palette.lists[(chroma && !shared) as usize]);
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
        let reused = colours.len();
        if reused < most {
            let more = self.c.golomb(0)?;
            if reused + more > most {
                return None;
            }
            colours.resize(reused + more, [1 << (depth - 1); 3])
        }
        for c in parts.clone() {
            for v in &mut colours[reused..] {
                v[c] = self.c.raw(depth) as u16
            }
        }
        let escapes = colours.is_empty() || self.c.bypass();
        let last = colours.len() + escapes as usize - 1;
        let turned = last > 0 && self.c.bin(TRANSPOSE);
        if escapes {
            if !chroma && self.p.qp_delta && !self.delta_known {
                self.quantiser()?
            }
            if tree != Tree::Luma && self.sh.chroma_qp && !self.chroma_known {
                self.chroma_quantiser()
            }
        }
        let (dx, dy) = (self.dx, self.dy);
        let (w, h) = if chroma {
            (u.w >> dx, u.h >> dy)
        } else {
            (u.w, u.h)
        };
        // Work on lines in scanning direction.
        let across = if turned { h } else { w };
        let mut map = vec![0u8; w * h];
        let mut escaped = vec![[0u32; 3]; if escapes { w * h } else { 0 }];
        // Even lines run forwards and odd lines backwards.
        let place = |i: usize| {
            let (x, y) = (i % across, i / across);
            y * across + if y & 1 == 1 { across - 1 - x } else { x }
        };
        let (mut kind, mut start) = (false, 0);
        let mut first = true;
        let mut index = 0;
        let (mut above, mut before_above) = (false, false);
        let count = w * h;
        for from in (0..count).step_by(16) {
            let to = (from + 16).min(count);
            // For every sample: continues the run, and copies the last line.
            let mut runs = [(false, false); 16];
            for i in from..to {
                let mut copy = false;
                if last > 0 && i > 0 {
                    let distance = (i - start - 1).min(4);
                    let context = if kind {
                        [5, 6, 6, 7, 7][distance]
                    } else {
                        distance
                    };
                    copy = self.c.bin(RUN_COPY + context)
                }
                if last > 0 && !copy {
                    above = i >= across && !above && self.c.bin(COPY_ABOVE);
                    kind = above;
                    start = i
                }
                runs[i - from] = (copy, above)
            }
            for i in from..to {
                let at = place(i);
                let (copy, above) = runs[i - from];
                if above {
                    map[at] = map[at - across];
                    continue;
                }
                if last > 0 && !copy {
                    let range = last - !first as usize;
                    index = if range > 0 {
                        self.c.truncated(range)
                    } else {
                        0
                    };
                    first = false;
                    if i > 0 {
                        // The same colour would have continued the last run.
                        let before = place(i - 1);
                        let was_above = if i > from {
                            runs[i - from - 1].1
                        } else {
                            before_above
                        };
                        let taken = if was_above {
                            at.checked_sub(across).map_or(u8::MAX, |a| map[a])
                        } else {
                            map[before]
                        };
                        index += (index >= taken as usize) as usize
                    }
                    if index > last {
                        return None;
                    }
                }
                map[at] = index as u8
            }
            before_above = runs[to - from - 1].1;
            if !escapes {
                continue;
            }
            for c in parts.clone() {
                for i in from..to {
                    let at = place(i);
                    let (x, y) = if turned {
                        (at / across, at % across)
                    } else {
                        (at % across, at / across)
                    };
                    let there = tree != Tree::Single
                        || c == 0
                        || x & ((1 << dx) - 1) == 0 && y & ((1 << dy) - 1) == 0;
                    if there && map[at] as usize == last {
                        escaped[at][c] = self.c.golomb(5)?.min(1 << 16) as u32
                    }
                }
            }
        }
        self.no_residuals(u);
        self.finish_unit(u);
        self.cover(u);
        for c in parts {
            let (sx, sy) = if c > 0 && !chroma { (dx, dy) } else { (0, 0) };
            let quantiser = if c == 0 {
                u.unit.qp
            } else {
                u.unit.chroma[c - 1]
            } as i32
                + self.s.low();
            let q = quantiser.max(self.s.min_skip_qp) as usize;
            let scale = [40u64, 45, 51, 57, 64, 72][q % 6] << (q / 6);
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
                    let at = if turned {
                        x * across + y
                    } else {
                        y * across + x
                    };
                    let i = map[at] as usize;
                    *v = match colours.get(i) {
                        Some(colour) => colour[c],
                        None => ((escaped[at][c] as u64 * scale + 32) >> 6).min(top) as u16,
                    }
                }
            }
        }
        // Colours that were not used again stay behind the new ones.
        let room = if tree == Tree::Single || shared {
            63
        } else {
            31
        };
        for (v, used) in list.into_iter().zip(used) {
            if !used && colours.len() < room {
                colours.push(v)
            }
        }
        if !self.dual() {
            self.palette.lists[1] = vec![]
        }
        self.palette.lists[(chroma && !shared) as usize] = colours;
        Some(())
    }
}
