// AV1 7.11.3.4 normative interpolation kernels in 1/16 sample phases.
const FILTERS: [[[i32; 8]; 16]; 6] = [
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [0, 2, -6, 126, 8, -2, 0, 0],
        [0, 2, -10, 122, 18, -4, 0, 0],
        [0, 2, -12, 116, 28, -8, 2, 0],
        [0, 2, -14, 110, 38, -10, 2, 0],
        [0, 2, -14, 102, 48, -12, 2, 0],
        [0, 2, -16, 94, 58, -12, 2, 0],
        [0, 2, -14, 84, 66, -12, 2, 0],
        [0, 2, -14, 76, 76, -14, 2, 0],
        [0, 2, -12, 66, 84, -14, 2, 0],
        [0, 2, -12, 58, 94, -16, 2, 0],
        [0, 2, -12, 48, 102, -14, 2, 0],
        [0, 2, -10, 38, 110, -14, 2, 0],
        [0, 2, -8, 28, 116, -12, 2, 0],
        [0, 0, -4, 18, 122, -10, 2, 0],
        [0, 0, -2, 8, 126, -6, 2, 0],
    ],
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [0, 2, 28, 62, 34, 2, 0, 0],
        [0, 0, 26, 62, 36, 4, 0, 0],
        [0, 0, 22, 62, 40, 4, 0, 0],
        [0, 0, 20, 60, 42, 6, 0, 0],
        [0, 0, 18, 58, 44, 8, 0, 0],
        [0, 0, 16, 56, 46, 10, 0, 0],
        [0, -2, 16, 54, 48, 12, 0, 0],
        [0, -2, 14, 52, 52, 14, -2, 0],
        [0, 0, 12, 48, 54, 16, -2, 0],
        [0, 0, 10, 46, 56, 16, 0, 0],
        [0, 0, 8, 44, 58, 18, 0, 0],
        [0, 0, 6, 42, 60, 20, 0, 0],
        [0, 0, 4, 40, 62, 22, 0, 0],
        [0, 0, 4, 36, 62, 26, 0, 0],
        [0, 0, 2, 34, 62, 28, 2, 0],
    ],
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [-2, 2, -6, 126, 8, -2, 2, 0],
        [-2, 6, -12, 124, 16, -6, 4, -2],
        [-2, 8, -18, 120, 26, -10, 6, -2],
        [-4, 10, -22, 116, 38, -14, 6, -2],
        [-4, 10, -22, 108, 48, -18, 8, -2],
        [-4, 10, -24, 100, 60, -20, 8, -2],
        [-4, 10, -24, 90, 70, -22, 10, -2],
        [-4, 12, -24, 80, 80, -24, 12, -4],
        [-2, 10, -22, 70, 90, -24, 10, -4],
        [-2, 8, -20, 60, 100, -24, 10, -4],
        [-2, 8, -18, 48, 108, -22, 10, -4],
        [-2, 6, -14, 38, 116, -22, 10, -4],
        [-2, 6, -10, 26, 120, -18, 8, -2],
        [-2, 4, -6, 16, 124, -12, 6, -2],
        [0, 2, -2, 8, 126, -6, 2, -2],
    ],
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [0, 0, 0, 120, 8, 0, 0, 0],
        [0, 0, 0, 112, 16, 0, 0, 0],
        [0, 0, 0, 104, 24, 0, 0, 0],
        [0, 0, 0, 96, 32, 0, 0, 0],
        [0, 0, 0, 88, 40, 0, 0, 0],
        [0, 0, 0, 80, 48, 0, 0, 0],
        [0, 0, 0, 72, 56, 0, 0, 0],
        [0, 0, 0, 64, 64, 0, 0, 0],
        [0, 0, 0, 56, 72, 0, 0, 0],
        [0, 0, 0, 48, 80, 0, 0, 0],
        [0, 0, 0, 40, 88, 0, 0, 0],
        [0, 0, 0, 32, 96, 0, 0, 0],
        [0, 0, 0, 24, 104, 0, 0, 0],
        [0, 0, 0, 16, 112, 0, 0, 0],
        [0, 0, 0, 8, 120, 0, 0, 0],
    ],
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [0, 0, -4, 126, 8, -2, 0, 0],
        [0, 0, -8, 122, 18, -4, 0, 0],
        [0, 0, -10, 116, 28, -6, 0, 0],
        [0, 0, -12, 110, 38, -8, 0, 0],
        [0, 0, -12, 102, 48, -10, 0, 0],
        [0, 0, -14, 94, 58, -10, 0, 0],
        [0, 0, -12, 84, 66, -10, 0, 0],
        [0, 0, -12, 76, 76, -12, 0, 0],
        [0, 0, -10, 66, 84, -12, 0, 0],
        [0, 0, -10, 58, 94, -14, 0, 0],
        [0, 0, -10, 48, 102, -12, 0, 0],
        [0, 0, -8, 38, 110, -12, 0, 0],
        [0, 0, -6, 28, 116, -10, 0, 0],
        [0, 0, -4, 18, 122, -8, 0, 0],
        [0, 0, -2, 8, 126, -4, 0, 0],
    ],
    [
        [0, 0, 0, 128, 0, 0, 0, 0],
        [0, 0, 30, 62, 34, 2, 0, 0],
        [0, 0, 26, 62, 36, 4, 0, 0],
        [0, 0, 22, 62, 40, 4, 0, 0],
        [0, 0, 20, 60, 42, 6, 0, 0],
        [0, 0, 18, 58, 44, 8, 0, 0],
        [0, 0, 16, 56, 46, 10, 0, 0],
        [0, 0, 14, 54, 48, 12, 0, 0],
        [0, 0, 12, 52, 52, 12, 0, 0],
        [0, 0, 12, 48, 54, 14, 0, 0],
        [0, 0, 10, 46, 56, 16, 0, 0],
        [0, 0, 8, 44, 58, 18, 0, 0],
        [0, 0, 6, 42, 60, 20, 0, 0],
        [0, 0, 4, 40, 62, 22, 0, 0],
        [0, 0, 4, 36, 62, 26, 0, 0],
        [0, 0, 2, 34, 62, 30, 0, 0],
    ],
];
pub(super) fn predict(
    src: &[u16],
    dst: &mut [u16],
    stride: usize,
    height: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    mv: [i32; 2],
    p: usize,
    filter: [u8; 2],
    depth: usize,
) -> Option<()> {
    sample(
        src,
        &mut dst[y * stride + x..],
        stride,
        stride,
        height,
        x,
        y,
        w,
        h,
        mv,
        p,
        filter,
        depth,
    )
}
pub(super) fn sample(
    src: &[u16],
    dst: &mut [u16],
    out_stride: usize,
    stride: usize,
    height: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    mv: [i32; 2],
    p: usize,
    filter: [u8; 2],
    depth: usize,
) -> Option<()> {
    interpolate(
        src,
        stride,
        height,
        x,
        y,
        w,
        h,
        mv,
        p,
        filter,
        depth,
        false,
        |i, j, v| dst[j * out_stride + i] = v as u16,
    )
}
pub(super) fn compound(
    src: &[u16],
    dst: &mut [i32],
    stride: usize,
    height: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    mv: [i32; 2],
    p: usize,
    filter: [u8; 2],
    depth: usize,
) -> Option<()> {
    interpolate(
        src,
        stride,
        height,
        x,
        y,
        w,
        h,
        mv,
        p,
        filter,
        depth,
        true,
        |i, j, v| dst[j * w + i] += v,
    )
}
fn interpolate(
    src: &[u16],
    stride: usize,
    height: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    mv: [i32; 2],
    p: usize,
    filter: [u8; 2],
    depth: usize,
    compound: bool,
    mut emit: impl FnMut(usize, usize, i32),
) -> Option<()> {
    let extra = if !compound {
        0
    } else if depth == 12 {
        2
    } else {
        4
    };
    if w > 64 || h > 64 {
        return None;
    }
    let [dy, dx] = mv.map(|v| v << (1 - p));
    let kernel = |len: usize, phase: i32, filter: usize| {
        let idx = if len <= 4 && filter < 3 {
            4 + usize::from(filter == 1)
        } else {
            filter
        };
        FILTERS.get(idx).map(|f| f[(phase & 15) as usize])
    };
    let col = |i: usize, t: i32| (i as i32 + (dx >> 4) + t).clamp(0, stride as i32 - 1) as usize;
    let row = |i: usize, t: i32| (i as i32 + (dy >> 4) + t).clamp(0, height as i32 - 1) as usize;
    if (dy | dx) & 15 == 0 {
        for j in y..y + h {
            let from = row(j, 0) * stride;
            for i in x..x + w {
                emit(i - x, j - y, (src[from + col(i, 0)] as i32) << extra);
            }
        }
        return Some(());
    }
    let fx = kernel(w, dx, filter[1] as usize)?;
    let fy = kernel(h, dy, filter[0] as usize)?;
    let shift = if depth == 12 { 5 } else { 3 };
    let mut tmp = [0i32; 71 * 64];
    for j in 0..h + 7 {
        let start = row(y + j, -3) * stride;
        for i in 0..w {
            let val = fx
                .iter()
                .enumerate()
                .map(|(t, c)| c * src[start + col(x + i, t as i32 - 3)] as i32)
                .sum::<i32>();
            tmp[j * w + i] = (val + (1 << (shift - 1))) >> shift;
        }
    }
    for j in 0..h {
        for i in 0..w {
            let val = fy
                .iter()
                .enumerate()
                .map(|(t, c)| c * tmp[(j + t) * w + i])
                .sum::<i32>();
            let round = 14 - shift - extra;
            let sample = (val + (1 << (round - 1))) >> round;
            emit(
                i,
                j,
                if compound {
                    sample
                } else {
                    sample.clamp(0, (1 << depth) - 1)
                },
            );
        }
    }
    Some(())
}
