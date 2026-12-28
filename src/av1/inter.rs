// Single-reference zero-motion prediction with lossless residuals.
use super::residual::{Edge, Residual};
use super::{
    Symbols,
    partition::{Context, Tree},
};
use std::sync::Arc;
#[derive(Clone)]
pub(super) struct Model {
    tree: Tree,
    coef: Residual,
    skip: [[usize; 3]; 3],
    inter: [usize; 3],
    reference: [[[usize; 3]; 6]; 3],
    motion: [[usize; 4]; 22],
    obmc: [[usize; 3]; 22],
    new_mv: [[usize; 3]; 6],
    zero_mv: [[usize; 3]; 2],
    ref_mv: [[usize; 3]; 6],
}
fn binary(x: usize) -> [usize; 3] {
    [x, 32768, 0]
}
impl Default for Model {
    fn default() -> Self {
        Self {
            tree: Default::default(),
            coef: Residual::default(),
            skip: [31671, 16515, 4576].map(binary),
            inter: binary(806),
            reference: [
                [4897, 1555, 4236, 8650, 904, 1444],
                [16973, 16751, 19647, 24773, 11014, 15087],
                [29744, 30279, 31194, 31895, 26875, 30304],
            ]
            .map(|x| x.map(binary)),
            motion: [
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [7651, 24760, 32768, 0],
                [4738, 24765, 32768, 0],
                [5391, 25528, 32768, 0],
                [19419, 26810, 32768, 0],
                [5123, 23606, 32768, 0],
                [11606, 24308, 32768, 0],
                [26260, 29116, 32768, 0],
                [20360, 28062, 32768, 0],
                [21679, 26830, 32768, 0],
                [29516, 30701, 32768, 0],
                [28898, 30397, 32768, 0],
                [30878, 31335, 32768, 0],
                [32507, 32558, 32768, 0],
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [28799, 31390, 32768, 0],
                [26431, 30774, 32768, 0],
                [28973, 31594, 32768, 0],
                [29742, 31203, 32768, 0],
            ],
            obmc: [
                [16384, 32768, 0],
                [16384, 32768, 0],
                [16384, 32768, 0],
                [10437, 32768, 0],
                [9371, 32768, 0],
                [9301, 32768, 0],
                [17432, 32768, 0],
                [14423, 32768, 0],
                [15142, 32768, 0],
                [25817, 32768, 0],
                [22823, 32768, 0],
                [22083, 32768, 0],
                [30128, 32768, 0],
                [31014, 32768, 0],
                [31560, 32768, 0],
                [32638, 32768, 0],
                [16384, 32768, 0],
                [16384, 32768, 0],
                [23664, 32768, 0],
                [20901, 32768, 0],
                [24008, 32768, 0],
                [26879, 32768, 0],
            ],
            new_mv: [24035, 16630, 15339, 8386, 12222, 4676].map(binary),
            zero_mv: [2175, 1054].map(binary),
            ref_mv: [23974, 24188, 17848, 28622, 24312, 19923].map(binary),
        }
    }
}
impl Model {
    pub(super) fn inherit_key(
        &mut self,
        mut tree: Tree,
        mut skip: [[usize; 3]; 3],
        mut coef: Residual,
    ) {
        tree.reset_counts();
        for c in &mut skip {
            c[2] = 0
        }
        self.tree = tree;
        self.skip = skip;
        coef.reset_counts();
        self.coef = coef;
    }
    pub fn decode(
        &mut self,
        data: &[u8],
        update: bool,
        width: usize,
        height: usize,
        sb: usize,
        temporal: bool,
        switchable: bool,
        warped: bool,
        refs: &[usize; 7],
        frames: &[Option<Arc<Vec<u16>>>; 8],
        depth: usize,
    ) -> Option<Arc<Vec<u16>>> {
        let mut image = None;
        let mut top = vec![vec![Edge::default(); width / 4]; 3];
        let mut reference = None;
        let mut grid = vec![0u8; width * height / 16];
        let mut s = Symbols::new(data, update)?;
        let mut above = vec![Context::default(); width / 4 + 32];
        for y in (0..height).step_by(sb) {
            let mut side = [[Edge::default(); 32]; 3];
            let mut left = vec![Context::default(); sb / 4];
            for x in (0..width).step_by(sb) {
                self.tree.root(x, y, sb);
                while let Some(b) = self.tree.next(&mut s, &above, &left, width, height)? {
                    let adjacent = usize::from(b.x > 0) + usize::from(b.y > 0);
                    let skip_ctx =
                        above[b.x / 4].skip as usize + left[(b.y % sb) / 4].skip as usize;
                    let skip = s.read(&mut self.skip[skip_ctx])? != 0;
                    if s.read(&mut self.inter)? != 1 {
                        return None;
                    }
                    let at = |x: usize, y: usize| {
                        if x < width / 4 && y < height / 4 {
                            grid[y * (width / 4) + x] as usize
                        } else {
                            0
                        }
                    };
                    let (cx, cy, w, h) = (b.x / 4, b.y / 4, b.w / 4, b.h / 4);
                    let up = at(cx, cy.wrapping_sub(1));
                    let side_ref = at(cx.wrapping_sub(1), cy);
                    let mut pick = |index: usize, first: usize, other: usize| -> Option<usize> {
                        let mut count = 0i32;
                        for mask in [up, side_ref] {
                            count += i32::from(first & mask != 0) - i32::from(other & mask != 0);
                        }
                        let ctx = (1 + count.signum()) as usize;
                        s.read(&mut self.reference[ctx][index])
                    };
                    let r = if pick(0, 15, 112)? != 0 {
                        if pick(1, 48, 64)? != 0 {
                            6
                        } else {
                            4 + pick(5, 16, 32)?
                        }
                    } else if pick(2, 3, 12)? != 0 {
                        2 + pick(4, 4, 8)?
                    } else {
                        pick(3, 1, 2)?
                    };
                    let mask = 1 << r;
                    // Match spatial references in the near and outer rings.
                    let scan = |row: bool, d: usize| {
                        let (a, b, n) = if row { (cx, cy, w) } else { (cy, cx, h) };
                        let (a, b) = if d == 1 {
                            (a, b.wrapping_sub(1))
                        } else {
                            (a | 1, (b + (b & 1)).wrapping_sub(d))
                        };
                        (0..n.min(16))
                            .step_by(if n >= 16 {
                                4
                            } else if d > 1 {
                                2
                            } else {
                                1
                            })
                            .any(|i| (if row { at(a + i, b) } else { at(b, a + i) }) == mask)
                    };
                    let top_right = w.max(h) <= 16 && at(cx + w, cy.wrapping_sub(1)) == mask;
                    let top_left = at(cx.wrapping_sub(1), cy.wrapping_sub(1)) == mask;
                    let a = scan(true, 1) || top_right;
                    let l = scan(false, 1);
                    let near = a as usize + l as usize;
                    let total = (a || top_left || scan(true, 3) || h > 1 && scan(true, 5)) as usize
                        + (l || scan(false, 3) || w > 1 && scan(false, 5)) as usize;
                    if s.read(&mut self.new_mv[[total.min(1), 3, 5][near]])? == 0 {
                        return None;
                    }
                    if s.read(&mut self.zero_mv[temporal as usize])? != 0 {
                        s.read(&mut self.ref_mv[[total, 2 + total, 5][near]])?;
                    }
                    let has_warp = warped && (near > 0 || top_left);
                    for row in cy..(cy + h).min(height / 4) {
                        let start = row * width / 4;
                        grid[start + cx..start + (cx + w).min(width / 4)].fill(mask as u8)
                    }
                    if switchable && adjacent > 0 && b.w.min(b.h) >= 8 {
                        let size = match (b.w, b.h) {
                            (8, 8) => 3,
                            (8, 16) => 4,
                            (16, 8) => 5,
                            (16, 16) => 6,
                            (16, 32) => 7,
                            (32, 16) => 8,
                            (32, 32) => 9,
                            (32, 64) => 10,
                            (64, 32) => 11,
                            (64, 64) => 12,
                            (64, 128) => 13,
                            (128, 64) => 14,
                            (128, 128) => 15,
                            (8, 32) => 18,
                            (32, 8) => 19,
                            (16, 64) => 20,
                            (64, 16) => 21,
                            _ => return None,
                        };
                        if s.read(if has_warp {
                            &mut self.motion[size][..]
                        } else {
                            &mut self.obmc[size][..]
                        })? != 0
                        {
                            return None;
                        }
                    }
                    if image.is_none() {
                        reference = Some(r);
                        image = Some(frames[refs[r]].clone()?)
                    }
                    let chroma = (b.w >= 8 || b.x % 8 != 0) && (b.h >= 8 || b.y % 8 != 0);
                    let pixels = width * height;
                    for dy in (0..b.h.min(height - b.y)).step_by(64) {
                        for dx in (0..b.w.min(width - b.x)).step_by(64) {
                            for plane in 0..if chroma { 3 } else { 1 } {
                                let p = usize::from(plane != 0);
                                let origin = [0, pixels, pixels + pixels / 4][plane];
                                let stride = width >> p;
                                let x0 = ((b.x + dx) >> p) & !3;
                                let y0 = ((b.y + dy) >> p) & !3;
                                let pw = (b.w.min(64) >> p).max(4);
                                let ph = (b.h.min(64) >> p).max(4);
                                let bottom = (y0 + ph).min(height >> p);
                                let right = (x0 + pw).min(stride);
                                if p == 1 && b.w.min(b.h) < 8 {
                                    // A shared chroma transform can cover up to four
                                    // distinct 4x4 luma predictors.
                                    for j in (y0..bottom).step_by(2) {
                                        for i in (x0..right).step_by(2) {
                                            let bit = grid[(j / 2) * (width / 4) + i / 2];
                                            let idx = bit.trailing_zeros() as usize;
                                            if reference == Some(idx) {
                                                continue;
                                            }
                                            let src = frames[*refs.get(idx)?].as_ref()?;
                                            let dest = Arc::make_mut(image.as_mut()?);
                                            for line in j..j + 2 {
                                                let start = origin + line * stride + i;
                                                dest[start..start + 2]
                                                    .copy_from_slice(&src[start..start + 2]);
                                            }
                                        }
                                    }
                                } else if reference != Some(r) {
                                    let src = frames[refs[r]].as_ref()?;
                                    let dest = Arc::make_mut(image.as_mut()?);
                                    for line in y0..bottom {
                                        let range = origin + line * stride + x0
                                            ..origin + line * stride + right;
                                        dest[range.clone()].copy_from_slice(&src[range]);
                                    }
                                }
                                if skip {
                                    top[plane][x0 / 4..right / 4].fill(Edge::default());
                                    let start = (y0 % (sb >> p)) / 4;
                                    side[plane][start..start + (bottom - y0) / 4]
                                        .fill(Edge::default());
                                    continue;
                                }
                                let dst = Arc::make_mut(image.as_mut()?);
                                for j in (y0..bottom).step_by(4) {
                                    for i in (x0..right).step_by(4) {
                                        let diff = self.coef.block(
                                            &mut s,
                                            p,
                                            pw == 4 && ph == 4,
                                            &mut top[plane][i / 4],
                                            &mut side[plane][j % (sb >> p) / 4],
                                        )?;
                                        for k in 0..16 {
                                            let a = origin + (j + k / 4) * stride + i + k % 4;
                                            dst[a] = (dst[a] as i32 + diff[k])
                                                .clamp(0, (1 << depth) - 1)
                                                as u16;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let ctx = Context {
                        skip,
                        width: b.w,
                        height: b.h,
                        ..Default::default()
                    };
                    above[b.x / 4..(b.x + b.w) / 4].fill(ctx.clone());
                    left[b.y % sb / 4..(b.y % sb + b.h) / 4].fill(ctx);
                }
            }
        }
        s.finish()?;
        self.tree.reset_counts();
        self.coef.reset_counts();
        self.inter[2] = 0;
        for c in &mut self.motion {
            c[3] = 0
        }
        for c in self
            .skip
            .iter_mut()
            .chain(self.reference.iter_mut().flatten())
            .chain(self.obmc.iter_mut())
            .chain(self.new_mv.iter_mut())
            .chain(self.zero_mv.iter_mut())
            .chain(self.ref_mv.iter_mut())
        {
            c[2] = 0
        }
        image
    }
}
