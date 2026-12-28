// Single-reference translation prediction with lossless residuals.
use super::residual::{Edge, Residual};
use super::{
    Symbols,
    partition::{Context, Tree},
};
use std::sync::Arc;
#[derive(Clone)]
pub(super) struct Model {
    tree: Tree,
    vectors: super::motion::Motion,
    drl: [[usize; 3]; 3],
    coef: Residual,
    skip: [[usize; 3]; 3],
    inter: [[usize; 3]; 4],
    intra: super::intra::Intra,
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
            vectors: Default::default(),
            drl: [13104, 24560, 18945].map(binary),
            coef: Residual::default(),
            skip: [31671, 16515, 4576].map(binary),
            inter: [806, 16662, 20186, 26538].map(binary),
            intra: Default::default(),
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
        mut intra: super::intra::Intra,
    ) {
        tree.reset_counts();
        for c in &mut skip {
            c[2] = 0
        }
        self.tree = tree;
        self.skip = skip;
        coef.reset_counts();
        self.coef = coef;
        intra.reset();
        self.intra = intra;
    }
    pub fn decode(
        &mut self,
        data: &[u8],
        update: bool,
        width: usize,
        height: usize,
        sb: usize,
        field: &mut super::motion::Field,
        transforms: &[super::motion::Global; 7],
        precision: usize,
        filter: usize,
        switchable: bool,
        warped: bool,
        refs: &[usize; 7],
        frames: &[Option<Arc<Vec<u16>>>; 8],
        depth: usize,
        screen: bool,
        filter_intra: bool,
        edge: bool,
    ) -> Option<Arc<Vec<u16>>> {
        let mut image: Option<Arc<Vec<u16>>> = None;
        let pixels = width * height;
        let mut done = [pixels / 16, pixels / 64, pixels / 64].map(|n| vec![false; n]);
        let mut uv_top = vec![false; width / 8 + 16];
        let mut top = vec![vec![Edge::default(); width / 4]; 3];
        let mut reference = None;
        let mut grid = vec![0u8; width * height / 16];
        let mut sizes = vec![[1u8; 2]; grid.len()];
        let mut vectors = vec![([0i32; 2], false); grid.len()];
        let mut s = Symbols::new(data, update)?;
        let mut above = vec![Context::default(); width / 4 + 32];
        for y in (0..height).step_by(sb) {
            let mut uv_side = [false; 16];
            let mut side = [[Edge::default(); 32]; 3];
            let mut left = vec![Context::default(); sb / 4];
            for x in (0..width).step_by(sb) {
                self.tree.root(x, y, sb);
                while let Some(b) = self.tree.next(&mut s, &above, &left, width, height)? {
                    let adjacent = usize::from(b.x > 0) + usize::from(b.y > 0);
                    let skip_ctx =
                        above[b.x / 4].skip as usize + left[(b.y % sb) / 4].skip as usize;
                    let skip = s.read(&mut self.skip[skip_ctx])? != 0;
                    let count = usize::from(b.y > 0 && above[b.x / 4].intra)
                        + usize::from(b.x > 0 && left[(b.y % sb) / 4].intra);
                    let context = match (adjacent, count) {
                        (_, 0) => 0,
                        (1, 1) => 2,
                        (2, 1) => 1,
                        _ => 3,
                    };
                    if s.read(&mut self.inter[context])? == 0 {
                        let target = image.get_or_insert_with(|| Arc::new(vec![0; pixels * 3 / 2]));
                        self.intra.block(
                            &mut s,
                            b,
                            skip,
                            &mut above,
                            &mut left,
                            width,
                            height,
                            sb,
                            screen,
                            filter_intra,
                            edge,
                            depth,
                            Arc::make_mut(target).as_mut_slice(),
                            &mut done,
                            &mut uv_top,
                            &mut uv_side,
                            &mut top,
                            &mut side,
                            &mut self.coef,
                            None,
                            None,
                        )?;
                        continue;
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
                    let mut stack: Vec<([i32; 2], usize)> = Vec::with_capacity(8);
                    let mut new_near = false;
                    let mut add = |x: usize, y: usize, close: bool, weight: usize| {
                        if at(x, y) != mask {
                            return false;
                        }
                        let (v, is_new) = vectors[y * (width / 4) + x];
                        new_near |= close && is_new;
                        if let Some(e) = stack.iter_mut().find(|e| e.0 == v) {
                            e.1 += weight
                        } else if stack.len() < 8 {
                            stack.push((v, weight + if close { 1024 } else { 0 }))
                        }
                        true
                    };
                    let mut sides = [false; 2];
                    let mut near = 0;

                    for d in [1, 3, 5] {
                        for axis in 0..2 {
                            let (a, b, n, other) = if axis == 0 {
                                (cx, cy, w, h)
                            } else {
                                (cy, cx, h, w)
                            };
                            if d == 5 && other == 1 {
                                continue;
                            }
                            let (a, b) = if d == 1 {
                                (a, b.wrapping_sub(1))
                            } else {
                                (a | 1, (b + (b & 1)).wrapping_sub(d))
                            };
                            let step = if n >= 16 {
                                4
                            } else if d > 1 {
                                2
                            } else {
                                1
                            };
                            for i in (0..n.min(16)).step_by(step) {
                                let (x, y) = if axis == 0 { (a + i, b) } else { (b, a + i) };
                                sides[axis] |= add(x, y, d == 1, step * 2);
                            }
                        }
                        if d == 1 {
                            if w.max(h) <= 16 {
                                sides[0] |= add(cx + w, cy.wrapping_sub(1), true, 4)
                            }
                            near = sides[0] as usize + sides[1] as usize;
                            let top_left = add(cx.wrapping_sub(1), cy.wrapping_sub(1), false, 4);
                            sides[0] |= top_left;
                        }
                    }
                    let total = sides[0] as usize + sides[1] as usize;
                    let gm = transforms[r].vector(b, precision);
                    let mut temporal = field.enabled;
                    if field.enabled {
                        let mut sample = |x: usize, y: usize| {
                            if let Some(v) = field.lookup(x, y, r, precision) {
                                if x == cx && y == cy {
                                    temporal = (0..2).any(|i| (v[i] - gm[i]).abs() >= 16)
                                }
                                if let Some(e) = stack.iter_mut().find(|e| e.0 == v) {
                                    e.1 += 2
                                } else if stack.len() < 8 {
                                    stack.push((v, 2))
                                }
                            }
                        };
                        for j in (0..h.min(16)).step_by(if h >= 16 { 4 } else { 2 }) {
                            for i in (0..w.min(16)).step_by(if w >= 16 { 4 } else { 2 }) {
                                sample(cx + i, cy + j)
                            }
                        }
                        if w.min(h) >= 2 && w.max(h) < 16 {
                            for (i, j) in [
                                (cx.wrapping_sub(2), cy + h),
                                (cx + w, cy + h),
                                (cx + w, cy + h - 2),
                            ] {
                                if i / (sb / 4) == cx / (sb / 4) && j / (sb / 4) == cy / (sb / 4) {
                                    sample(i, j)
                                }
                            }
                        }
                    }
                    stack.sort_by_key(|e| std::cmp::Reverse(e.1));
                    // Extend a short stack with motion from other past references.
                    let limit = w.min(h).min(16).min(width / 4 - cx).min(height / 4 - cy);
                    for axis in 0..2 {
                        let mut i = 0;
                        while i < limit && stack.len() < 2 {
                            let (x, y) = if axis == 0 {
                                (cx + i, cy.wrapping_sub(1))
                            } else {
                                (cx.wrapping_sub(1), cy + i)
                            };
                            if x >= width / 4 || y >= height / 4 {
                                break;
                            }
                            let k = y * (width / 4) + x;
                            if grid[k] != 0 {
                                let mut v = vectors[k].0;
                                let other = grid[k].trailing_zeros() as usize;
                                if (field.distance[other] < 0) != (field.distance[r] < 0) {
                                    v = v.map(|a| -a)
                                }
                                if !stack.iter().any(|e| e.0 == v) {
                                    stack.push((v, 2))
                                }
                            }
                            i += sizes[k][axis] as usize;
                        }
                    }
                    let new_ctx =
                        [total.min(1), 3 - new_near as usize, 5 - new_near as usize][near];
                    let new = s.read(&mut self.new_mv[new_ctx])? == 0;
                    let global = !new && s.read(&mut self.zero_mv[temporal as usize])? == 0;
                    let mv = if global {
                        gm
                    } else {
                        let mut idx = if new {
                            0
                        } else {
                            s.read(&mut self.ref_mv[[total, 2 + total, 5][near]])?
                        };
                        if new || idx > 0 {
                            for _ in 0..2 {
                                if idx + 1 >= stack.len() {
                                    break;
                                }
                                let ctx = usize::from(stack[idx].1 < 1024)
                                    + usize::from(stack[idx + 1].1 < 1024);
                                if s.read(&mut self.drl[ctx])? == 0 {
                                    break;
                                }
                                idx += 1;
                            }
                        }
                        let mut mv = stack.get(idx).map_or(gm, |e| e.0);
                        if new {
                            let diff = self.vectors.read(&mut s, precision)?;
                            for i in 0..2 {
                                mv[i] += diff[i];
                                if mv[i].abs() >= 16384 {
                                    return None;
                                }
                            }
                        }
                        mv
                    };
                    let global_warp = global && transforms[r].affine && b.w.min(b.h) >= 8;
                    let mut warp = if global_warp && precision != 0 {
                        transforms[r].warp()
                    } else {
                        None
                    };
                    let mut samples = Vec::new();
                    if warped && switchable && b.w.min(b.h) >= 8 && !global_warp {
                        let mut first = None;
                        let mut scanned = 0;
                        let mut collect = |x: usize, y: usize| {
                            if at(x, y) != mask || scanned >= 8 {
                                return;
                            }
                            let k = y * (width / 4) + x;
                            let [w, h] = sizes[k].map(usize::from);
                            let [dy, dx] = vectors[k].0;
                            let mid =
                                |pos: usize, n: usize| ((pos & !(n - 1)) * 4 + n * 2 - 1) as i32;
                            let sample = [mid(x, w), mid(y, h), dx, dy];
                            scanned += 1;
                            first.get_or_insert(sample);
                            if (dy - mv[0]).abs() + (dx - mv[1]).abs()
                                <= b.w.max(b.h).clamp(16, 112) as i32
                            {
                                samples.push(sample)
                            }
                        };
                        let mut tl = true;
                        let mut tr = true;
                        for axis in 0..2 {
                            let (a, b, n, limit) = if axis == 0 {
                                (cx, cy, w, width / 4)
                            } else {
                                (cy, cx, h, height / 4)
                            };
                            if b == 0 {
                                continue;
                            }
                            let mut i = 0;
                            while i < n && a + i < limit {
                                let (x, y) = if axis == 0 {
                                    (a + i, b - 1)
                                } else {
                                    (b - 1, a + i)
                                };
                                let size = sizes[y * (width / 4) + x][axis] as usize;
                                if i == 0 && n <= size {
                                    tl &= a % size == 0;
                                    if axis == 0 {
                                        tr &= size - a % size <= n
                                    }
                                }
                                collect(x, y);
                                i += size;
                            }
                        }
                        if tl {
                            collect(cx.wrapping_sub(1), cy.wrapping_sub(1))
                        }
                        if tr && w.max(h) <= 16 {
                            collect(cx + w, cy.wrapping_sub(1))
                        }
                        if samples.is_empty() {
                            samples.extend(first)
                        }
                    }
                    let has_warp = !samples.is_empty();
                    for row in cy..(cy + h).min(height / 4) {
                        let start = row * width / 4;
                        if row % 2 == 1 {
                            for col in (cx | 1..(cx + w).min(width / 4)).step_by(2) {
                                field.store(col, row, r, mv)
                            }
                        }
                        sizes[start + cx..start + (cx + w).min(width / 4)].fill([w as u8, h as u8]);
                        vectors[start + cx..start + (cx + w).min(width / 4)].fill((mv, new));
                        grid[start + cx..start + (cx + w).min(width / 4)].fill(mask as u8)
                    }
                    if switchable && !global_warp && adjacent > count && b.w.min(b.h) >= 8 {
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
                        let motion = s.read(if has_warp {
                            &mut self.motion[size][..]
                        } else {
                            &mut self.obmc[size][..]
                        })?;
                        if motion == 1 {
                            return None;
                        }
                        if motion == 2 {
                            warp = super::warp::Warp::local(b, mv, &samples)
                        }
                    }
                    if filter == 4 && (mv[0] | mv[1]) & 7 != 0 && warp.is_none() {
                        return None;
                    }
                    if image.is_none() {
                        reference = Some(r);
                        image = Some(frames[refs[r]].clone()?)
                    }
                    let chroma = (b.w >= 8 || b.x % 8 != 0) && (b.h >= 8 || b.y % 8 != 0);
                    if chroma {
                        uv_top[b.x / 8..b.x / 8 + (b.w / 8).max(1)].fill(false);
                        uv_side[b.y % sb / 8..b.y % sb / 8 + (b.h / 8).max(1)].fill(false);
                    }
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
                                for row in y0 / 4..bottom / 4 {
                                    let start = row * (stride / 4);
                                    done[plane][start + x0 / 4..start + right / 4].fill(true);
                                }
                                if let Some(transform) = warp.as_ref().filter(|_| pw.min(ph) >= 8) {
                                    let src = frames[refs[r]].as_ref()?;
                                    let dest = Arc::make_mut(image.as_mut()?);
                                    transform.predict(
                                        &src[origin..],
                                        &mut dest[origin..],
                                        stride,
                                        height >> p,
                                        x0,
                                        y0,
                                        right - x0,
                                        bottom - y0,
                                        p,
                                        depth,
                                    )?;
                                } else if p == 1
                                    && b.w.min(b.h) < 8
                                    && (y0..bottom).step_by(2).all(|j| {
                                        (x0..right)
                                            .step_by(2)
                                            .all(|i| grid[(j / 2) * (width / 4) + i / 2] != 0)
                                    })
                                {
                                    // A shared chroma transform can cover up to four
                                    // distinct 4x4 luma predictors.
                                    for j in (y0..bottom).step_by(2) {
                                        for i in (x0..right).step_by(2) {
                                            let bit = grid[(j / 2) * (width / 4) + i / 2];
                                            let idx = bit.trailing_zeros() as usize;
                                            let v = vectors[(j / 2) * (width / 4) + i / 2].0;
                                            if reference == Some(idx) && v == [0; 2] {
                                                continue;
                                            }
                                            let src = frames[*refs.get(idx)?].as_ref()?;
                                            let dest = Arc::make_mut(image.as_mut()?);
                                            super::subpel::predict(
                                                &src[origin..],
                                                &mut dest[origin..],
                                                stride,
                                                height >> p,
                                                i,
                                                j,
                                                2,
                                                2,
                                                v,
                                                p,
                                                if filter == 4 { 0 } else { filter },
                                                depth,
                                            )?;
                                        }
                                    }
                                } else if reference != Some(r) || mv != [0; 2] {
                                    let src = frames[refs[r]].as_ref()?;
                                    let dest = Arc::make_mut(image.as_mut()?);
                                    super::subpel::predict(
                                        &src[origin..],
                                        &mut dest[origin..],
                                        stride,
                                        height >> p,
                                        x0,
                                        y0,
                                        right - x0,
                                        bottom - y0,
                                        mv,
                                        p,
                                        if filter == 4 { 0 } else { filter },
                                        depth,
                                    )?;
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
        self.vectors.reset();
        for d in &mut self.drl {
            d[2] = 0
        }
        self.coef.reset_counts();
        for a in &mut self.inter {
            a[2] = 0
        }
        self.intra.reset();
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
