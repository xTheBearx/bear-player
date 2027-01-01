// Inverse transforms, H.265 8.6.4. A one-dimensional pass works on whole
// rows of coefficients, so every column is transformed at the same time.
const COS: [i32; 33] = [
    64, 90, 90, 90, 89, 88, 87, 85, 83, 82, 80, 78, 75, 73, 70, 67, 64, 61, 57, 54, 50, 46, 43, 38,
    36, 31, 25, 22, 18, 13, 9, 4, 0,
];
/// The 32-point matrix. Smaller sizes use every second, fourth or eighth row.
static MATRIX: [[i32; 32]; 32] = {
    let mut m = [[0; 32]; 32];
    let mut k = 0;
    while k < 32 {
        let mut n = 0;
        while n < 32 {
            let mut a = k * (2 * n + 1) % 128;
            if a > 64 {
                a = 128 - a
            }
            m[k][n] = if a > 32 { -COS[64 - a] } else { COS[a] };
            n += 1
        }
        k += 1
    }
    m
};
/// Coefficients or residual samples of one block, in raster order.
pub type Block = [i32; 1024];

#[inline(always)]
fn expand<const N: usize>(src: &[[i32; N]], even: &mut [[i32; N]; 32], used: usize, size: usize) {
    let step = N / size;
    let half = size / 2;
    let mut odd = [[0i32; N]; 16];
    let mut j = 1;
    while j < size && j * step < used {
        let row = &src[j * step];
        let factors = &MATRIX[32 / size * j];
        for (o, &f) in odd[..half].iter_mut().zip(factors) {
            for i in 0..N {
                o[i] += f * row[i]
            }
        }
        j += 2
    }
    for k in 0..half {
        let e = even[k];
        for i in 0..N {
            even[k][i] = e[i] + odd[k][i];
            even[size - 1 - k][i] = e[i] - odd[k][i];
        }
    }
    // The mirrored half overwrote nothing: rows above `half` were unused.
}
#[inline(always)]
fn pass<const N: usize>(
    src: &[[i32; N]],
    out: &mut [[i32; N]],
    used: usize,
    (shift, limit): (u32, i32),
) {
    let add = 1 << (shift - 1);
    let quarter = N / 4;
    let mut even = [[0i32; N]; 32];
    let [a, b, c, d] = [&src[0], &src[quarter], &src[2 * quarter], &src[3 * quarter]];
    for i in 0..N {
        let (s, t) = (64 * (a[i] + c[i]), 64 * (a[i] - c[i]));
        let (u, v) = (83 * b[i] + 36 * d[i], 36 * b[i] - 83 * d[i]);
        even[0][i] = s + u;
        even[1][i] = t + v;
        even[2][i] = t - v;
        even[3][i] = s - u;
    }
    let mut size = 8;
    while size <= N {
        expand(src, &mut even, used, size);
        size *= 2
    }
    for (o, e) in out[..N].iter_mut().zip(&even) {
        for i in 0..N {
            o[i] = ((e[i] + add) >> shift).clamp(-limit - 1, limit)
        }
    }
}
#[inline(always)]
fn transpose<const N: usize>(src: &[[i32; N]; N], out: &mut [[i32; N]]) {
    for (y, row) in out[..N].iter_mut().enumerate() {
        for x in 0..N {
            row[x] = src[x][y]
        }
    }
}
wide! {
    fn square<const N: usize>(block: &mut Block, cols: usize, rows: usize, shift: u32) {
        let mut temp = [[0; N]; N];
        let data = block.as_chunks_mut::<N>().0;
        pass::<N>(data, &mut temp, rows,(7,32767));
        transpose(&temp, data);
        pass::<N>(data, &mut temp, cols,(shift,i32::MAX - 1));
        transpose(&temp, data);
    }
}
/// `cols` and `rows` bound the coefficients that can be nonzero.
pub fn inverse(block: &mut Block, l: usize, (cols, rows): (usize, usize), shift: u32) {
    if cols == 1 && rows == 1 {
        let v = (((64 * block[0] + 64) >> 7) * 64 + (1 << (shift - 1))) >> shift;
        block[..1 << (2 * l)].fill(v);
        return;
    }
    match l {
        2 => square::<4>(block, cols, rows, shift),
        3 => square::<8>(block, cols, rows, shift),
        4 => square::<16>(block, cols, rows, shift),
        _ => square::<32>(block, cols, rows, shift),
    }
}
const SINE: [[i32; 4]; 4] = [
    [29, 55, 74, 84],
    [74, 74, 0, -74],
    [84, -29, -74, 55],
    [55, -84, 74, -29],
];
/// The 4x4 sine transform of intra luma blocks.
pub fn sine(block: &mut Block, shift: u32) {
    let mut temp = [0; 16];
    for x in 0..4 {
        for y in 0..4 {
            let sum: i32 = (0..4).map(|k| SINE[k][y] * block[4 * k + x]).sum();
            temp[4 * y + x] = ((sum + 64) >> 7).clamp(-32768, 32767)
        }
    }
    for y in 0..4 {
        for x in 0..4 {
            let sum: i32 = (0..4).map(|k| SINE[k][x] * temp[4 * y + k]).sum();
            block[4 * y + x] = (sum + (1 << (shift - 1))) >> shift
        }
    }
}
/// Direct evaluation with a wider range, for extended precision profiles.
pub fn extended(block: &mut Block, l: usize, sine: bool, (shift, range): (u32, usize)) {
    let n = 1 << l;
    let factor = |k: usize, i: usize| {
        if sine {
            SINE[k][i] as i64
        } else {
            MATRIX[k * (32 / n)][i] as i64
        }
    };
    let limit = 1i64 << range;
    let mut temp = vec![0i64; n * n];
    for x in 0..n {
        for y in 0..n {
            let sum: i64 = (0..n).map(|k| factor(k, y) * block[n * k + x] as i64).sum();
            temp[n * y + x] = ((sum + 64) >> 7).clamp(-limit, limit - 1)
        }
    }
    for y in 0..n {
        for x in 0..n {
            let sum: i64 = (0..n).map(|k| factor(k, x) * temp[n * y + k]).sum();
            block[n * y + x] = ((sum + (1 << (shift - 1))) >> shift) as i32
        }
    }
}
wide! {
    /// Add a residual to predicted samples.
    pub fn add(plane: &mut [u16], stride: usize, block: &Block, n: usize, max: i32) {
        for (row, res) in plane.chunks_mut(stride).zip(block.chunks_exact(n)).take(n) {
            for (p, r) in row[..n].iter_mut().zip(res) {
                *p = (*p as i32 + r).clamp(0, max) as u16
            }
        }
    }
}

#[cfg(test)]
fn random_block(seed: &mut u32, n: usize, cols: usize, rows: usize) -> Block {
    let mut a = [0; 1024];
    for y in 0..rows {
        for x in 0..cols {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            a[y * n + x] = (*seed >> 20) as i32 - 2048
        }
    }
    a
}
#[test]
fn fast_transforms_equal_the_matrix() {
    let mut seed = 7u32;
    for l in 2..=5 {
        let n = 1usize << l;
        for (cols, rows) in [(1, 1), (n, n), (n / 2, 1), (1, n), (3.min(n), n / 2)] {
            let mut a = random_block(&mut seed, n, cols, rows);
            let mut b = a;
            inverse(&mut a, l, (cols, rows), 12);
            extended(&mut b, l, false, (12, 15));
            assert_eq!(a[..n * n], b[..n * n]);
        }
    }
    let mut a = [0; 1024];
    a[..16].copy_from_slice(&std::array::from_fn::<_, 16, _>(|i| 91 * i as i32 - 700));
    let mut b = a;
    sine(&mut a, 12);
    extended(&mut b, 2, true, (12, 15));
    assert_eq!(a, b);
}
