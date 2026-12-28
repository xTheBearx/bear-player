//! AV1 7.11.3.9–10. Blend upper predictions before left predictions.
use super::{partition::Block, subpel};
use std::sync::Arc;
fn mask(n: usize) -> Option<&'static [u32]> {
    Some(match n {
        2 => &[45, 64],
        4 => &[39, 50, 59, 64],
        8 => &[36, 42, 48, 53, 57, 61, 64, 64],
        16 => &[
            34, 37, 40, 43, 46, 49, 52, 54, 56, 58, 60, 61, 64, 64, 64, 64,
        ],
        32 => &[
            33, 35, 36, 38, 40, 41, 43, 44, 45, 47, 48, 50, 51, 52, 53, 55, 56, 57, 58, 59, 60, 60,
            61, 62, 64, 64, 64, 64, 64, 64, 64, 64,
        ],
        _ => return None,
    })
}
pub(super) fn blend(
    dst: &mut [u16],
    width: usize,
    height: usize,
    b: Block,
    p: usize,
    x0: usize,
    y0: usize,
    right: usize,
    bottom: usize,
    grid: &[u8],
    vectors: &[([i32; 2], bool)],
    sizes: &[[u8; 2]],
    refs: &[usize; 7],
    frames: &[Option<Arc<Vec<u16>>>; 8],
    origin: usize,
    filters: &[[u8; 2]],
    depth: usize,
) -> Option<()> {
    let stride = width >> p;
    let mut tmp = [0u16; 64 * 32];
    for axis in 0..2 {
        if axis == 0 && (b.w >> p) * (b.h >> p) < 64 {
            continue;
        }
        let (along, across, len, extent) = if axis == 0 {
            (b.x, b.y, b.w, b.h)
        } else {
            (b.y, b.x, b.h, b.w)
        };
        if across == 0 {
            continue;
        }
        let mut count = 0;
        let mut offset = 0;
        let limit = (len / 4).ilog2().min(4);
        let size = (extent / 2).min(32) >> p;
        let weights = mask(size)?;
        while offset < len && count < limit {
            let u = ((along + offset) / 4) | 1;
            let v = across / 4 - 1;
            let (cx, cy) = if axis == 0 { (u, v) } else { (v, u) };
            if cx >= width / 4 || cy >= height / 4 {
                break;
            }
            let k = cy * (width / 4) + cx;
            let step = (sizes[k][axis] as usize).clamp(2, 16) * 4;
            let span = step.min(len - offset) >> p;
            let (x, y, w, h) = if axis == 0 {
                ((along + offset) >> p, across >> p, span, size)
            } else {
                (across >> p, (along + offset) >> p, size, span)
            };
            offset += step;
            if grid[k] == 0 {
                continue;
            }
            count += 1;
            if x >= right || y >= bottom || x + w <= x0 || y + h <= y0 {
                continue;
            }
            let r = grid[k].trailing_zeros() as usize;
            let src = frames[*refs.get(r)?].as_ref()?;
            subpel::sample(
                &src[origin..],
                &mut tmp,
                w,
                stride,
                height >> p,
                x,
                y,
                w,
                h,
                vectors[k].0,
                p,
                filters[k],
                depth,
            )?;
            for j in y.max(y0)..bottom.min(y + h) {
                for i in x.max(x0)..right.min(x + w) {
                    let m = weights[if axis == 0 { j - y } else { i - x }];
                    let sample = tmp[(j - y) * w + i - x] as u32;
                    let value = &mut dst[j * stride + i];
                    *value = ((m * (*value as u32) + (64 - m) * sample + 32) >> 6) as u16;
                }
            }
        }
    }
    Some(())
}
