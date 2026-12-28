use super::{
    Symbols,
    residual::{Edge, Residual},
};
// AV1 section 9.3, contexts for lossless DC prediction blocks.
pub(super) fn tile(
    data: &[u8],
    update: bool,
    width: usize,
    height: usize,
    screen: bool,
    intrabc: bool,
    filter: bool,
    edge: bool,
    sb: usize,
    depth: usize,
    model: Option<&mut super::inter::Model>,
) -> Option<Vec<u16>> {
    let mut s = Symbols::new(data, update)?;
    use super::partition::*;
    let mut tree = Tree::default();
    let mut copy = intrabc.then(|| super::intrabc::CopyModel::new(width, height));
    let mut intra = Intra::default();
    let mut ym = super::tables::YMODE;
    let mut skip_cdf = [31671, 16515, 4576].map(|v| [v, 32768, 0]);
    let mut coef = Residual::default();
    let pixels = width * height;
    let mid = 1i32 << (depth - 1);
    let mut out = vec![mid as u16; pixels * 3 / 2];
    let mut done = [pixels / 16, pixels / 64, pixels / 64].map(|n| vec![false; n]);
    let mut uv_top = vec![false; width / 8 + 16];
    let mut above = vec![Context::default(); width / 4 + 32];
    let mut top = vec![vec![Edge::default(); width / 4]; 3];
    for sy in (0..height).step_by(sb) {
        let mut left = [[Edge::default(); 32]; 3];
        let mut uv_side = [false; 16];
        let mut side = vec![Context::default(); sb / 4];
        for sx in (0..width).step_by(sb) {
            tree.root(sx, sy, sb);
            while let Some(block) = tree.next(&mut s, &above, &side, width, height)? {
                let (bx, by) = (block.x, block.y);
                let u = &above[bx / 4];
                let l = &side[(by % sb) / 4];
                let skip = s.read(&mut skip_cdf[u.skip as usize + l.skip as usize])? != 0;
                intra.block(
                    &mut s,
                    block,
                    skip,
                    &mut above,
                    &mut side,
                    width,
                    height,
                    sb,
                    screen,
                    filter,
                    edge,
                    depth,
                    &mut out,
                    &mut done,
                    &mut uv_top,
                    &mut uv_side,
                    &mut top,
                    &mut left,
                    &mut coef,
                    copy.as_mut(),
                    Some(&mut ym),
                )?;
            }
        }
    }
    s.finish()?;
    if let Some(model) = model {
        model.inherit_key(tree, skip_cdf, coef, intra)
    }
    Some(out)
}

// A lossless prediction transform spans two successive 4x2 filter steps.
pub(super) fn filtered(
    out: &[u16],
    x: usize,
    y: usize,
    w: usize,
    mode: usize,
    mid: i32,
) -> [i32; 16] {
    let k = y * w + x;
    let top = if y != 0 { out[k - w] as i32 } else { mid - 1 };
    let left = if x != 0 { out[k - 1] as i32 } else { mid + 1 };
    let mut p = [0; 7];
    p[0] = match (x, y) {
        (0, 0) => mid,
        (0, _) => top,
        (_, 0) => left,
        _ => out[k - w - 1] as i32,
    };
    for i in 0..4 {
        p[i + 1] = if y != 0 {
            out[k - w + i] as i32
        } else if x != 0 {
            left
        } else {
            mid - 1
        }
    }
    let mut pred = [0; 16];
    for j in 0..2 {
        for i in 0..2 {
            p[5 + i] = if x != 0 {
                out[k + (2 * j + i) * w - 1] as i32
            } else if y != 0 {
                top
            } else {
                mid + 1
            }
        }
        for i in 0..8 {
            let value = super::tables::TAPS[mode * 8 + i]
                .iter()
                .zip(p)
                .map(|(a, b)| a * b)
                .sum::<i32>();
            pred[8 * j + i] = ((value + 8) >> 4).clamp(0, 2 * mid - 1)
        }
        p[0] = p[6];
        p[1..5].copy_from_slice(&pred[4..8]);
    }
    pred
}

fn predict(
    data: &[u16],
    x: usize,
    y: usize,
    w: usize,
    mode: usize,
    dc: i32,
    mid: i32,
) -> [i32; 16] {
    if mode == 0 || mode == 13 {
        return [dc; 16];
    }
    let k = y * w + x;
    let a = |i| {
        if y > 0 {
            data[k - w + i] as i32
        } else if x > 0 {
            data[k - 1] as i32
        } else {
            mid - 1
        }
    };
    let l = |i| {
        if x > 0 {
            data[k + w * i - 1] as i32
        } else if y > 0 {
            data[k - w] as i32
        } else {
            mid + 1
        }
    };
    let corner = if y > 0 && x > 0 {
        data[k - w - 1] as i32
    } else if x > 0 {
        l(0)
    } else if y > 0 {
        a(0)
    } else {
        mid
    };
    let weights = [255, 149, 85, 64];
    std::array::from_fn(|k| {
        let x = k % 4;
        let y = k / 4;
        let top = a(x);
        let left = l(y);
        let vert = weights[y] * top + (256 - weights[y]) * l(3);
        let hor = weights[x] * left + (256 - weights[x]) * a(3);
        match mode {
            1 => top,
            2 => left,
            9 => (vert + hor + 256) >> 9,
            10 => (vert + 128) >> 8,
            11 => (hor + 128) >> 8,
            _ => {
                let base = top + left - corner;
                let dl = (base - left).abs();
                let dt = (base - top).abs();
                let dc = (base - corner).abs();
                if dl <= dt && dl <= dc {
                    left
                } else if dt <= dc {
                    top
                } else {
                    corner
                }
            }
        }
    })
}

#[derive(Clone)]
pub(super) struct Intra {
    palette: super::palette::Palette,
    fmode: [usize; 6],
    filter_cdf: [[usize; 3]; 20],
    cfl_sign: [usize; 9],
    cfl_alpha: [[usize; 17]; 6],
    cfl: [[usize; 15]; 13],
    angles: [[usize; 8]; 8],
    uv: [[usize; 14]; 13],
    inter_y: [[usize; 14]; 4],
}
impl Default for Intra {
    fn default() -> Self {
        let palette = super::palette::Palette::default();
        let fmode = [8949, 12776, 17211, 29558, 32768, 0];
        let filter_cdf = [
            4621, 6743, 5893, 7866, 12551, 9394, 12408, 14301, 12756, 22343, 0, 0, 0, 0, 0, 0,
            12770, 10368, 20229, 18101,
        ]
        .map(|v| [v, 32768, 0]);
        let cfl_sign = [1418, 2123, 13340, 18405, 26972, 28343, 32294, 32768, 0];
        let cfl_alpha = super::tables::ALPHA;
        let cfl = super::tables::CFL;
        let angles = super::tables::ANGLE;
        let uv = super::tables::UV;
        let inter_y = [
            [
                22801, 23489, 24293, 24756, 25601, 26123, 26606, 27418, 27945, 29228, 29685, 30349,
                32768, 0,
            ],
            [
                18673, 19845, 22631, 23318, 23950, 24649, 25527, 27364, 28152, 29701, 29984, 30852,
                32768, 0,
            ],
            [
                19770, 20979, 23396, 23939, 24241, 24654, 25136, 27073, 27830, 29360, 29730, 30659,
                32768, 0,
            ],
            [
                20155, 21301, 22838, 23178, 23261, 23533, 23703, 24804, 25352, 26575, 27016, 28049,
                32768, 0,
            ],
        ];

        Self {
            palette,
            fmode,
            filter_cdf,
            cfl_sign,
            cfl_alpha,
            cfl,
            angles,
            uv,
            inter_y,
        }
    }
}
impl Intra {
    pub fn reset(&mut self) {
        self.palette.reset();
        self.fmode[5] = 0;
        self.cfl_sign[8] = 0;
        for a in &mut self.filter_cdf {
            a[2] = 0
        }
        for a in &mut self.cfl_alpha {
            a[16] = 0
        }
        for a in &mut self.cfl {
            a[14] = 0
        }
        for a in &mut self.angles {
            a[7] = 0
        }
        for a in &mut self.uv {
            a[13] = 0
        }
        for a in &mut self.inter_y {
            a[13] = 0
        }
    }
    pub fn block(
        &mut self,
        mut s: &mut Symbols,
        block: super::partition::Block,
        skip: bool,
        above: &mut [super::partition::Context],
        side: &mut [super::partition::Context],
        width: usize,
        height: usize,
        sb: usize,
        screen: bool,
        filter: bool,
        edge: bool,
        depth: usize,
        out: &mut [u16],
        done: &mut [Vec<bool>; 3],
        uv_top: &mut [bool],
        uv_side: &mut [bool],
        top: &mut [Vec<Edge>],
        left: &mut [[Edge; 32]; 3],
        coef: &mut Residual,
        mut copy: Option<&mut super::intrabc::CopyModel>,
        ym: Option<&mut [[usize; 14]; 25]>,
    ) -> Option<()> {
        use super::partition::*;
        let Self {
            palette,
            fmode,
            filter_cdf,
            cfl_sign,
            cfl_alpha,
            cfl,
            angles,
            uv,
            inter_y,
        } = self;
        let (bx, by, bw, bh) = (block.x, block.y, block.w, block.h);
        let u = &above[bx / 4];
        let l = &side[(by % sb) / 4];
        let pixels = width * height;
        let mid = 1i32 << (depth - 1);
        let chroma = (bw >= 8 || bx % 8 != 0) && (bh >= 8 || by % 8 != 0);
        let mv = if let Some(model) = copy.as_mut() {
            model.read(&mut s, block, sb)?
        } else {
            None
        };
        let mode = if mv.is_some() {
            0
        } else {
            if let Some(ym) = ym {
                s.read(&mut ym[u.mode * 5 + l.mode])?
            } else {
                s.read(&mut inter_y[(bw.min(bh).ilog2() as usize - 2).min(3)])?
            }
        };
        let angle = |s: &mut Symbols, angles: &mut [[usize; 8]; 8], m: usize| -> Option<i32> {
            if !(1..=8).contains(&m) {
                return Some(0);
            }
            let delta = if bw * bh >= 64 {
                s.read(&mut angles[m - 1])? as i32 - 3
            } else {
                0
            };
            Some([0, 90, 180, 45, 135, 113, 157, 203, 67][m] + 3 * delta)
        };
        let ay = angle(&mut s, angles, mode)?;
        let mut alpha = [0i32; 3];
        let uv_mode = if chroma && mv.is_none() {
            s.read(if bw <= 8 && bh <= 8 {
                &mut cfl[mode][..]
            } else {
                &mut uv[mode][..]
            })?
        } else {
            0
        };
        if uv_mode == 13 {
            let joint = s.read(cfl_sign)? + 1;
            let sign = [joint / 3, joint % 3];
            for i in 0..2 {
                if sign[i] != 0 {
                    let v = 1 + s.read(&mut cfl_alpha[3 * (sign[i] - 1) + sign[1 - i]])? as i32;
                    alpha[i + 1] = if sign[i] == 1 { -v } else { v };
                }
            }
        }
        let auv = angle(&mut s, angles, uv_mode)?;
        let smooth = [u.smooth || l.smooth, uv_top[bx / 8] || uv_side[by % sb / 8]];
        if chroma {
            let v = (9..=11).contains(&uv_mode);
            uv_top[bx / 8..bx / 8 + (bw / 8).max(1)].fill(v);
            uv_side[by % sb / 8..by % sb / 8 + (bh / 8).max(1)].fill(v);
        }
        let mut cache: [Vec<u16>; 2] = Default::default();
        let colors = if mv.is_none() && screen && bw * bh >= 64 && bw.max(bh) <= 64 {
            let ctx = usize::from(!u.palette[0].is_empty()) + usize::from(!l.palette[0].is_empty());
            cache.clone_from(&l.palette);
            if by % 64 != 0 {
                for p in 0..2 {
                    cache[p].extend_from_slice(&u.palette[p]);
                    cache[p].sort_unstable();
                    cache[p].dedup()
                }
            }
            palette.read(
                &mut s,
                bw,
                bh,
                ctx,
                &mut cache,
                chroma && uv_mode == 0,
                mode == 0,
                depth,
            )?
        } else {
            Default::default()
        };
        let mut filt = None;
        if mv.is_none() && mode == 0 && filter && colors[0].is_empty() && bw.max(bh) <= 32 {
            let idx = match (bw, bh) {
                (4, 4) => 0,
                (4, 8) => 1,
                (8, 4) => 2,
                (8, 8) => 3,
                (8, 16) => 4,
                (16, 8) => 5,
                (16, 16) => 6,
                (16, 32) => 7,
                (32, 16) => 8,
                (32, 32) => 9,
                (4, 16) => 16,
                (16, 4) => 17,
                (8, 32) => 18,
                (32, 8) => 19,
                _ => return None,
            };
            if s.read(&mut filter_cdf[idx])? != 0 {
                filt = Some(s.read(fmode)?);
            }
        }
        let colors = palette.tokens(
            &mut s,
            bw.min(width - bx),
            bh.min(height - by),
            &mut cache,
            colors,
        )?;
        let state = Context {
            smooth: (9..=11).contains(&mode),
            mode: [0, 1, 2, 3, 4, 4, 4, 4, 3, 0, 1, 2, 0][mode],
            width: bw,
            height: bh,
            intra: true,
            skip,
            palette: cache,
        };
        above[bx / 4..(bx + bw) / 4].fill(state.clone());
        side[by % sb / 4..(by % sb + bh) / 4].fill(state);
        for dy in (0..bh.min(height - by)).step_by(64) {
            for dx in (0..bw.min(width - bx)).step_by(64) {
                let (bx, by) = (bx + dx, by + dy);
                let (bw, bh) = (bw.min(64), bh.min(64));
                for plane in 0..if chroma { 3 } else { 1 } {
                    let p = usize::from(plane != 0);
                    let w = width >> p;
                    let base = [0, pixels, pixels + pixels / 4][plane];
                    let pw = (bw >> p).max(4);
                    let ph = (bh >> p).max(4);
                    let x0 = (bx >> p) & !3;
                    let y0 = (by >> p) & !3;
                    for j in (0..ph.min((height >> p) - y0)).step_by(4) {
                        let y = y0 + j;
                        for i in (0..pw.min(w - x0)).step_by(4) {
                            let x = x0 + i;
                            let dst = base + y * w + x;
                            let mut sum = 0i32;
                            let mut count = 0;
                            if y > 0 {
                                for k in 0..4 {
                                    sum += out[dst - w + k] as i32
                                }
                                count += 4
                            }
                            if x > 0 {
                                for k in 0..4 {
                                    sum += out[dst + w * k - 1] as i32
                                }
                                count += 4
                            }
                            let dc = if count == 0 {
                                mid
                            } else {
                                (sum + count / 2) / count
                            };
                            let a = &mut top[plane][x / 4];
                            let b = &mut left[plane][y % (sb >> p) / 4];
                            let diff = if skip {
                                *a = Edge::default();
                                *b = *a;
                                [0; 16]
                            } else {
                                coef.block(&mut s, p, pw == 4 && ph == 4, a, b)?
                            };
                            // For lossless CfL each chroma prediction is 4x4.
                            let mut ac = [0i32; 16];
                            if alpha[plane] != 0 {
                                for k in 0..16 {
                                    let l = 2 * ((y + k / 4) * width + x + k % 4);
                                    ac[k] = 2 * [l, l + 1, l + width, l + width + 1]
                                        .map(|i| out[i] as i32)
                                        .iter()
                                        .sum::<i32>();
                                }
                                let mean = (ac.iter().sum::<i32>() + 8) >> 4;
                                for a in &mut ac {
                                    let v = (*a - mean) * alpha[plane];
                                    *a = v.signum() * ((v.abs() + 32) >> 6)
                                }
                            }
                            let dir = if plane == 0 { ay } else { auv };
                            let pred = if let Some(v) = mv {
                                super::intrabc::predict(&out[base..], &done[plane], w, x, y, p, v)?
                            } else if dir > 0 {
                                super::directional::predict(
                                    &out[base..],
                                    x,
                                    y,
                                    w,
                                    dir,
                                    edge,
                                    smooth[p],
                                    &done[plane],
                                    mid,
                                )
                            } else if plane == 0 && filt.is_some() {
                                filtered(&out, x, y, w, filt?, mid)
                            } else {
                                predict(
                                    &out[base..],
                                    x,
                                    y,
                                    w,
                                    if plane == 0 { mode } else { uv_mode },
                                    dc,
                                    mid,
                                )
                            };
                            done[plane][y / 4 * (w / 4) + x / 4] = true;
                            for k in 0..16 {
                                let dc = colors[plane]
                                    .get((j + k / 4) * pw.min(w - x0) + i + k % 4)
                                    .map_or(pred[k], |&v| v as i32);
                                out[dst + k / 4 * w + k % 4] = ((dc + ac[k]).clamp(0, 2 * mid - 1)
                                    + diff[k])
                                    .clamp(0, 2 * mid - 1)
                                    as u16;
                            }
                        }
                    }
                }
            }
        }
        Some(())
    }
}
