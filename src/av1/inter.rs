// Inter prediction with quantized or lossless residuals.
use super::residual::{Edge, Residual};
use super::{
    Symbols,
    partition::{Context, Tree},
};
use std::sync::Arc;
#[derive(Clone)]
pub(super) struct Model {
    pub(super) quant: Option<super::quant_inter::State>,
    skip_mode: [[usize; 3]; 3],
    modes: super::modes::Modes,
    comp_mode: [[usize; 3]; 5],
    tree: Tree,
    blend: super::blend::Model,
    vectors: super::motion::Motion,
    interp: [[usize; 4]; 16],
    drl: [[usize; 3]; 3],
    inter_intra: [[usize; 3]; 3],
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
            quant: None,
            modes: Default::default(),
            skip_mode: [32621, 20708, 8127].map(binary),
            comp_mode: [26828, 24035, 12031, 10640, 2901].map(binary),
            tree: Default::default(),
            blend: Default::default(),
            vectors: Default::default(),
            interp: [
                [31935, 32720, 32768, 0],
                [5568, 32719, 32768, 0],
                [422, 2938, 32768, 0],
                [28244, 32608, 32768, 0],
                [31206, 31953, 32768, 0],
                [4862, 32121, 32768, 0],
                [770, 1152, 32768, 0],
                [20889, 25637, 32768, 0],
                [31910, 32724, 32768, 0],
                [4120, 32712, 32768, 0],
                [305, 2247, 32768, 0],
                [27403, 32636, 32768, 0],
                [31022, 32009, 32768, 0],
                [2963, 32093, 32768, 0],
                [601, 943, 32768, 0],
                [14969, 21398, 32768, 0],
            ],
            inter_intra: [26887, 27597, 30237].map(binary),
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
    pub(super) fn inherit_partition(&mut self, mut tree: Tree, mut skip: [[usize; 3]; 3]) {
        tree.reset_counts();
        for c in &mut skip {
            c[2] = 0;
        }
        self.tree = tree;
        self.skip = skip;
    }
    pub(super) fn inherit_key(
        &mut self,
        tree: Tree,
        skip: [[usize; 3]; 3],
        mut coef: Residual,
        mut intra: super::intra::Intra,
    ) {
        self.inherit_partition(tree, skip);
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
        inter_intra: bool,
        dual: bool,
        joint: bool,
        masked: bool,
        post: super::filters::Filters,
        select: bool,
        compound: bool,
        skip_pair: Option<[usize; 2]>,
    ) -> Option<Arc<Vec<u16>>> {
        let mut restore = super::restoration::Grid::new(post.restore);
        let mut quant = self
            .quant
            .as_ref()
            .map(|_| super::quant_inter::Frame::new(width, height, select));
        let mut image: Option<Arc<Vec<u16>>> = None;
        let pixels = width * height;
        let mut done = [pixels / 16, pixels / 64, pixels / 64].map(|n| vec![false; n]);
        let mut uv_top = vec![false; width / 8 + 16];
        let mut top = vec![vec![Edge::default(); width / 4]; 3];
        let mut secondary = vec![[0i32; 2]; if compound { width * height / 16 } else { 0 }];
        let mut reference = None;
        let mut grid = vec![0u8; width * height / 16];
        let mut masks = vec![false; grid.len()];
        let mut average = vec![false; grid.len()];
        let mut skipped = vec![false; grid.len()];
        let mut sizes = vec![[1u8; 2]; grid.len()];
        let mut global_mode = vec![false; grid.len()];
        let mut blended = vec![false; grid.len()];
        let mut filters = vec![[0u8; 2]; grid.len()];
        let mut vectors = vec![([0i32; 2], false); grid.len()];
        let mut s = Symbols::new(data, update)?;
        let mut above = vec![Context::default(); width / 4 + 32];
        for y in (0..height).step_by(sb) {
            let mut uv_side = [false; 16];
            let mut side = [[Edge::default(); 32]; 3];
            let mut left = vec![Context::default(); sb / 4];
            for x in (0..width).step_by(sb) {
                if let Some(q) = self.quant.as_mut() {
                    restore.read(&mut s, &mut q.lr, x, y, sb)?;
                }
                self.tree.root(x, y, sb);
                while let Some(b) = self.tree.next(&mut s, &above, &left, width, height)? {
                    let adjacent = usize::from(b.x > 0) + usize::from(b.y > 0);
                    let skip_ctx =
                        above[b.x / 4].skip as usize + left[(b.y % sb) / 4].skip as usize;
                    let pitch = width / 4;
                    let index = b.y / 4 * pitch + b.x / 4;
                    let mode_ctx = usize::from(b.x != 0 && skipped[index - 1])
                        + usize::from(b.y != 0 && skipped[index - pitch]);
                    let pair_mode = skip_pair.is_some()
                        && b.w.min(b.h) >= 8
                        && s.read(&mut self.skip_mode[mode_ctx])? != 0;
                    let skip = pair_mode || s.read(&mut self.skip[skip_ctx])? != 0;
                    if let Some(q) = quant.as_mut()
                        && !skip
                    {
                        post.select(
                            &mut s,
                            &mut q.indices[b.y / 64 * width.div_ceil(64) + b.x / 64],
                        )?;
                    }
                    if let Some(state) = self.quant.as_mut() {
                        state
                            .coeff
                            .update_index(&mut s, b, sb, skip, quant.as_mut()?)?;
                    }
                    let count = usize::from(b.y > 0 && above[b.x / 4].intra)
                        + usize::from(b.x > 0 && left[(b.y % sb) / 4].intra);
                    let context = match (adjacent, count) {
                        (_, 0) => 0,
                        (1, 1) => 2,
                        (2, 1) => 1,
                        _ => 3,
                    };
                    if !pair_mode && s.read(&mut self.inter[context])? == 0 {
                        for row in b.y / 4..((b.y + b.h).min(height) / 4) {
                            let start = row * (width / 4);
                            sizes[start + b.x / 4..start + (b.x + b.w).min(width) / 4]
                                .fill([(b.w / 4) as u8, (b.h / 4) as u8])
                        }
                        let target = image.get_or_insert_with(|| Arc::new(vec![0; pixels * 3 / 2]));
                        if let Some(q) = quant.as_mut() {
                            super::quant::intra_block(
                                &mut s,
                                b,
                                skip,
                                None,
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
                                q,
                                self.quant.as_mut()?,
                            )?;
                            continue;
                        }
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
                    let chosen = if pair_mode {
                        skip_pair
                    } else if compound && b.w.min(b.h) >= 8 {
                        let ctx = if adjacent == 0 {
                            1
                        } else {
                            match (up.count_ones() > 1, side_ref.count_ones() > 1) {
                                (true, true) => 4,
                                (true, false) => 2 + usize::from(side_ref == 0 || side_ref > 8),
                                (false, true) => 2 + usize::from(up == 0 || up > 8),
                                (false, false) => usize::from((up > 8) ^ (side_ref > 8)),
                            }
                        };
                        if s.read(&mut self.comp_mode[ctx])? != 0 {
                            Some(self.modes.select(&mut s, up, side_ref, adjacent == 2)?)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some([first, second]) = chosen {
                        let (stack, ctx) = super::compound::candidates(
                            b,
                            width,
                            height,
                            [first, second],
                            field,
                            transforms,
                            precision,
                            &grid,
                            &sizes,
                            &vectors,
                            &secondary,
                            &global_mode,
                        );
                        let mut pair = stack[0].0;
                        let mut selected = [if filter == 4 { 0 } else { filter as u8 }; 2];
                        let mut weight = 8;
                        let mut map = Vec::new();
                        let mut invert = false;
                        let mut diff = false;
                        let mut is_new = false;
                        let mut avg = true;
                        let mut global_pair = false;
                        if !pair_mode {
                            let mode = s.read(&mut self.modes.mode[ctx])?;
                            let mut idx = usize::from(matches!(mode, 1 | 4 | 5));
                            if mode == 7 || idx == 1 {
                                for _ in 0..2 {
                                    if idx + 1 >= stack.len() {
                                        break;
                                    }
                                    let z = usize::from(stack[idx].1 < 1024)
                                        + usize::from(stack[idx + 1].1 < 1024);
                                    if s.read(&mut self.drl[z])? == 0 {
                                        break;
                                    }
                                    idx += 1;
                                }
                            }
                            pair = stack[idx].0;
                            if mode == 6 {
                                global_pair = true;
                                pair = [first, second].map(|r| transforms[r].vector(b, precision));
                            }
                            for l in 0..2 {
                                if mode == 7
                                    || (l == 1 && matches!(mode, 2 | 4))
                                    || (l == 0 && matches!(mode, 3 | 5))
                                {
                                    let d = self.vectors.read(&mut s, precision)?;
                                    for i in 0..2 {
                                        pair[l][i] += d[i];
                                        if pair[l][i].abs() >= 16384 {
                                            return None;
                                        }
                                    }
                                    is_new = true;
                                }
                            }
                            let group = (3 * usize::from(up == 64)
                                + 3 * usize::from(side_ref == 64)
                                + usize::from(cy > 0 && masks[index - pitch])
                                + usize::from(cx > 0 && masks[index - 1]))
                            .min(5);
                            if masked && s.read(&mut self.modes.group[group])? != 0 {
                                let size = match (b.w, b.h) {
                                    (8, 8) => 0,
                                    (8, 16) => 1,
                                    (16, 8) => 2,
                                    (16, 16) => 3,
                                    (16, 32) => 4,
                                    (32, 16) => 5,
                                    (32, 32) => 6,
                                    (8, 32) => 7,
                                    (32, 8) => 8,
                                    _ => 9,
                                };
                                diff = size == 9 || s.read(&mut self.modes.wedge[size])? != 0;
                                map = if diff {
                                    vec![0; b.w * b.h]
                                } else {
                                    super::blend::mask(
                                        b.w,
                                        b.h,
                                        s.read(&mut self.blend.indices[size])?,
                                    )
                                };
                                invert = s.read(&mut [16384, 32768, 0])? != 0;
                            } else if joint {
                                let a = field.distance[first];
                                let c = field.distance[second];
                                let ctx = 3 * usize::from(a.abs() == c.abs())
                                    + usize::from(up == 64 || cy > 0 && average[index - pitch])
                                    + usize::from(side_ref == 64 || cx > 0 && average[index - 1]);
                                avg = s.read(&mut self.modes.avg[ctx])? != 0;
                                if !avg {
                                    weight = super::modes::weight(a, c);
                                }
                            }
                            if filter == 4
                                && (!global_pair
                                    || transforms[first].translation
                                    || transforms[second].translation)
                            {
                                for d in 0..if dual { 2 } else { 1 } {
                                    let a = if up & (1 << first) != 0 {
                                        filters[index - pitch][d]
                                    } else {
                                        3
                                    };
                                    let l = if side_ref & (1 << first) != 0 {
                                        filters[index - 1][d]
                                    } else {
                                        3
                                    };
                                    let ctx = if a == l || l == 3 {
                                        a
                                    } else if a == 3 {
                                        l
                                    } else {
                                        3
                                    };
                                    selected[d] =
                                        s.read(&mut self.interp[8 * d + 4 + ctx as usize])? as u8;
                                }
                                if !dual {
                                    selected[1] = selected[0];
                                }
                            }
                        }
                        let a = frames[refs[first]].as_ref()?;
                        let c = frames[refs[second]].as_ref()?;
                        let dst = Arc::make_mut(
                            image.get_or_insert_with(|| Arc::new(vec![0; pixels * 3 / 2])),
                        );
                        if let Some(q) = quant.as_mut() {
                            q.begin(&mut s, self.quant.as_mut()?, b, skip)?;
                        }
                        for plane in 0..3 {
                            let sub = usize::from(plane != 0);
                            let base = [0, pixels, pixels + pixels / 4][plane];
                            let stride = width >> sub;
                            let x0 = b.x >> sub;
                            let end = (b.x + b.w).min(width) >> sub;
                            let y0 = b.y >> sub;
                            let bottom = (b.y + b.h).min(height) >> sub;
                            let mut values = [0i32; 4096];
                            let extra = if depth == 12 { 2 } else { 4 };
                            for ty in (y0..bottom).step_by(64) {
                                for tx in (x0..end).step_by(64) {
                                    let tw = (end - tx).min(64);
                                    let th = (bottom - ty).min(64);

                                    let mut second_pred = [0i32; 4096];
                                    for (r, src, mv, out) in [
                                        (first, a, pair[0], &mut values),
                                        (second, c, pair[1], &mut second_pred),
                                    ] {
                                        if global_pair
                                            && precision != 0
                                            && transforms[r].affine
                                            && (b.w.min(b.h) >> sub) >= 8
                                            && let Some(transform) = transforms[r].warp()
                                        {
                                            transform.compound(
                                                &src[base..],
                                                out,
                                                stride,
                                                height >> sub,
                                                tx,
                                                ty,
                                                tw,
                                                th,
                                                sub,
                                                depth,
                                            )?;
                                            continue;
                                        }
                                        super::subpel::compound(
                                            &src[base..],
                                            out,
                                            stride,
                                            height >> sub,
                                            tx,
                                            ty,
                                            tw,
                                            th,
                                            mv,
                                            sub,
                                            selected,
                                            depth,
                                        )?;
                                    }
                                    for j in 0..th {
                                        for i in 0..tw {
                                            let a = values[j * tw + i];
                                            let c = second_pred[j * tw + i];
                                            let mut m = weight * 4;
                                            if !map.is_empty() {
                                                let k = ((ty + j - y0) << sub) * b.w
                                                    + ((tx + i - x0) << sub);
                                                if sub == 0 && diff {
                                                    let sh = depth - 8 + extra;
                                                    let d = ((a - c).abs() + (1 << (sh - 1))) >> sh;
                                                    map[k] = (38 + d / 16).min(64);
                                                }
                                                m = if sub == 0 {
                                                    map[k]
                                                } else {
                                                    (map[k]
                                                        + map[k + 1]
                                                        + map[k + b.w]
                                                        + map[k + b.w + 1]
                                                        + if invert { 1 } else { 2 })
                                                        >> 2
                                                };
                                                if invert {
                                                    m = 64 - m;
                                                }
                                            }
                                            dst[base + (ty + j) * stride + tx + i] =
                                                ((m * a + (64 - m) * c + (32 << extra))
                                                    >> (6 + extra))
                                                    .clamp(0, (1 << depth) - 1)
                                                    as u16;
                                        }
                                    }
                                }
                            }
                            for row in y0..bottom {
                                let k = row / 4 * (stride / 4);
                                done[plane][k + x0 / 4..k + end / 4].fill(true);
                            }
                        }
                        let q = quant.as_mut()?;
                        for y in (0..b.h.min(height - b.y)).step_by(64) {
                            for x in (0..b.w.min(width - b.x)).step_by(64) {
                                for plane in 0..3 {
                                    let base = [0, pixels, pixels + pixels / 4][plane];
                                    q.plane(
                                        &mut s,
                                        self.quant.as_mut()?,
                                        plane,
                                        b,
                                        skip,
                                        (x, y),
                                        Some(&mut dst[base..]),
                                        depth,
                                    )?;
                                }
                            }
                        }
                        for row in cy..(cy + h).min(height / 4) {
                            let span = row * pitch + cx..row * pitch + (cx + w).min(pitch);
                            grid[span.clone()].fill((1 << first) | (1 << second));
                            global_mode[span.clone()].fill(global_pair);
                            skipped[span.clone()].fill(pair_mode);
                            average[span.clone()].fill(avg);
                            masks[span.clone()].fill(!map.is_empty());
                            vectors[span.clone()].fill((pair[0], is_new));
                            secondary[span.clone()].fill(pair[1]);
                            filters[span.clone()].fill(selected);
                            sizes[span].fill([w as u8, h as u8]);
                            if row % 2 != 0 {
                                for col in (cx | 1..(cx + w).min(pitch)).step_by(2) {
                                    field.store(col, row, first, pair[0]);
                                    field.store(col, row, second, pair[1]);
                                }
                            }
                        }
                        uv_top[b.x / 8..(b.x + b.w) / 8].fill(false);
                        uv_side[b.y % sb / 8..(b.y % sb + b.h) / 8].fill(false);
                        let ctx = Context {
                            skip,
                            width: b.w,
                            height: b.h,
                            ..Default::default()
                        };
                        above[cx..cx + w].fill(ctx.clone());
                        left[cy % (sb / 4)..cy % (sb / 4) + h].fill(ctx);
                        continue;
                    }
                    let mut pick = |index: usize, first: usize, other: usize| -> Option<usize> {
                        let mut count = 0i32;
                        for mask in [up, side_ref] {
                            count += (first & mask).count_ones() as i32
                                - (other & mask).count_ones() as i32;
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
                    let gm = transforms[r].vector(b, precision);
                    let mut add = |stack: &mut Vec<([i32; 2], usize)>,
                                   x: usize,
                                   y: usize,
                                   close: bool,
                                   weight: usize| {
                        if at(x, y) & mask == 0 {
                            return false;
                        }
                        let k = y * (width / 4) + x;
                        let (mut v, is_new) = vectors[k];
                        if grid[k].trailing_zeros() as usize != r {
                            v = secondary[k];
                        }
                        // A neighboring global block contributes the model at
                        // the current block center.
                        if global_mode[k]
                            && transforms[r].affine
                            && sizes[k][0].min(sizes[k][1]) >= 2
                        {
                            v = gm;
                        }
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

                    let mut temporal = field.enabled;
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
                            let mut i = 0;
                            while i < n.min(16) {
                                let (x, y) = if axis == 0 { (a + i, b) } else { (b, a + i) };
                                if x >= width / 4 || y >= height / 4 {
                                    break;
                                }
                                let len =
                                    step.max(n.min(sizes[y * (width / 4) + x][axis] as usize));
                                sides[axis] |= add(&mut stack, x, y, d == 1, len * 2);
                                i += len;
                            }
                        }
                        if d == 1 {
                            if w.max(h) <= 16 {
                                sides[0] |= add(&mut stack, cx + w, cy.wrapping_sub(1), true, 4)
                            }
                            near = sides[0] as usize + sides[1] as usize;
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
                                        if i / 16 == cx / 16 && j / 16 == cy / 16 {
                                            sample(i, j)
                                        }
                                    }
                                }
                            }
                            let top_left =
                                add(&mut stack, cx.wrapping_sub(1), cy.wrapping_sub(1), false, 4);
                            sides[0] |= top_left;
                        }
                    }
                    let total = sides[0] as usize + sides[1] as usize;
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
                            let mut sources = grid[k];
                            for l in 0..2 {
                                if sources == 0 {
                                    break;
                                }
                                let mut v = if l == 0 { vectors[k].0 } else { secondary[k] };
                                let other = sources.trailing_zeros() as usize;
                                sources &= sources - 1;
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
                    for (mv, _) in &mut stack {
                        super::motion::clamp_candidate(mv, b, width, height);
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

                    let small = b.w.min(b.h);
                    let large = b.w.max(b.h);
                    let blend = if inter_intra
                        && small >= 8
                        && large <= 32
                        && large <= 2 * small
                        && s.read(&mut self.inter_intra[(small.ilog2() - 3) as usize])? != 0
                    {
                        Some(self.blend.read(&mut s, b.w, b.h)?)
                    } else {
                        None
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
                            if at(x, y) != mask || scanned >= 8 || blended[y * (width / 4) + x] {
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
                        global_mode[start + cx..start + (cx + w).min(width / 4)].fill(global);
                        blended[start + cx..start + (cx + w).min(width / 4)].fill(blend.is_some());
                        sizes[start + cx..start + (cx + w).min(width / 4)].fill([w as u8, h as u8]);
                        vectors[start + cx..start + (cx + w).min(width / 4)].fill((mv, new));
                        grid[start + cx..start + (cx + w).min(width / 4)].fill(mask as u8)
                    }
                    let mut local = false;
                    let mut overlap = false;
                    if blend.is_none()
                        && switchable
                        && !global_warp
                        && (cy > 0
                            && (cx..(cx + w).min(width / 4))
                                .step_by(2)
                                .any(|x| grid[(cy - 1) * (width / 4) + (x | 1)] != 0)
                            || cx > 0
                                && (cy..(cy + h).min(height / 4))
                                    .step_by(2)
                                    .any(|y| grid[(y | 1) * (width / 4) + cx - 1] != 0))
                        && b.w.min(b.h) >= 8
                    {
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
                        overlap = motion == 1;
                        if motion == 2 {
                            local = true;
                            warp = super::warp::Warp::local(b, mv, &samples)
                        }
                    }
                    let mut selected = [filter as u8; 2];
                    if filter == 4 {
                        selected = [0; 2];
                        if !local && (!global || small < 8 || transforms[r].translation) {
                            for dir in 0..if dual { 2 } else { 1 } {
                                let k = cy * (width / 4) + cx;
                                let a = if up & mask != 0 {
                                    filters[k - width / 4][dir]
                                } else {
                                    3
                                };
                                let l = if side_ref & mask != 0 {
                                    filters[k - 1][dir]
                                } else {
                                    3
                                };
                                let ctx = if a == l || l == 3 {
                                    a
                                } else if a == 3 {
                                    l
                                } else {
                                    3
                                };
                                selected[dir] =
                                    s.read(&mut self.interp[8 * dir + ctx as usize])? as u8;
                            }
                            if !dual {
                                selected[1] = selected[0]
                            }
                        }
                    }
                    for row in cy..(cy + h).min(height / 4) {
                        let start = row * (width / 4);
                        filters[start + cx..start + (cx + w).min(width / 4)].fill(selected);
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
                    if let Some(q) = quant.as_mut() {
                        q.begin(&mut s, self.quant.as_mut()?, b, skip)?;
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
                                    // Split only the shared dimension. A 4x16 block
                                    // still needs the full eight-tap vertical filter.
                                    let (cw, ch) = (b.w / 2, b.h / 2);
                                    for j in (y0..bottom).step_by(ch) {
                                        for i in (x0..right).step_by(cw) {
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
                                                cw.min(right - i),
                                                ch.min(bottom - j),
                                                v,
                                                p,
                                                filters[(j / 2) * (width / 4) + i / 2],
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
                                        selected,
                                        depth,
                                    )?;
                                }
                                if let Some(m) = &blend {
                                    let dst = Arc::make_mut(image.as_mut()?);
                                    m.apply(
                                        &mut dst[origin..],
                                        stride,
                                        height >> p,
                                        x0,
                                        y0,
                                        pw,
                                        ph,
                                        p,
                                        depth,
                                    );
                                }
                                if overlap {
                                    let dest = Arc::make_mut(image.as_mut()?);
                                    super::overlap::blend(
                                        &mut dest[origin..],
                                        width,
                                        height,
                                        b,
                                        p,
                                        x0,
                                        y0,
                                        right,
                                        bottom,
                                        &grid,
                                        &vectors,
                                        &sizes,
                                        refs,
                                        frames,
                                        origin,
                                        &filters,
                                        depth,
                                    )?;
                                }
                                if let Some(q) = quant.as_mut() {
                                    let dst = if skip {
                                        None
                                    } else {
                                        Some(&mut Arc::make_mut(image.as_mut()?)[origin..])
                                    };
                                    q.plane(
                                        &mut s,
                                        self.quant.as_mut()?,
                                        plane,
                                        b,
                                        skip,
                                        (dx, dy),
                                        dst,
                                        depth,
                                    )?;
                                    continue;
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
        if let Some(q) = quant {
            self.quant.as_mut()?.reset();
            if post.active() {
                post.apply(
                    Arc::make_mut(image.as_mut()?).as_mut_slice(),
                    width,
                    height,
                    depth,
                    &q.edges,
                    &q.coded,
                    &q.indices,
                    &q.levels,
                    &grid,
                    &global_mode,
                    &restore,
                );
            }
        }
        self.modes.reset();
        self.tree.reset_counts();
        self.vectors.reset();
        self.blend.reset();
        for a in &mut self.interp {
            a[3] = 0
        }
        for d in self.drl.iter_mut().chain(self.inter_intra.iter_mut()) {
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
            .chain(self.skip_mode.iter_mut())
            .chain(self.comp_mode.iter_mut())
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
