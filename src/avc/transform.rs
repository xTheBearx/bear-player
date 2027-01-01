// Inverse transforms, ITU-T H.264 section 8.5. Coefficients are scaled while
// they are read. Blocks are cleared for the next macroblock after use.
use super::sample::Sample;

#[inline(always)]
fn add<P: Sample, const N: usize>(out: &mut [P], stride: usize, rows: &[[i32; N]; N], max: i32) {
    for (line, row) in out.chunks_mut(stride).zip(rows) {
        let line: &mut [P; N] = (&mut line[..N]).try_into().unwrap();
        for i in 0..N {
            line[i] = P::clip(line[i].int() + ((row[i] + 32) >> 6), max)
        }
    }
}
#[inline(always)]
fn flat<P: Sample, const N: usize>(out: &mut [P], stride: usize, dc: i32, max: i32) {
    let v = (dc + 32) >> 6;
    for line in out.chunks_mut(stride).take(N) {
        let line: &mut [P; N] = (&mut line[..N]).try_into().unwrap();
        for p in line {
            *p = P::clip(p.int() + v, max)
        }
    }
}
#[inline(always)]
fn pass4(a: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
    let mut o = [[0; 4]; 4];
    for i in 0..4 {
        let e = a[0][i].wrapping_add(a[2][i]);
        let f = a[0][i].wrapping_sub(a[2][i]);
        let g = (a[1][i] >> 1).wrapping_sub(a[3][i]);
        let h = a[1][i].wrapping_add(a[3][i] >> 1);
        o[0][i] = e.wrapping_add(h);
        o[1][i] = f.wrapping_add(g);
        o[2][i] = f.wrapping_sub(g);
        o[3][i] = e.wrapping_sub(h)
    }
    o
}
#[inline(always)]
fn turn<const N: usize>(a: [[i32; N]; N]) -> [[i32; N]; N] {
    let mut o = [[0; N]; N];
    for i in 0..N {
        for j in 0..N {
            o[i][j] = a[j][i]
        }
    }
    o
}
/// Add a 4x4 residual. `single` marks a block with nothing but a DC value.
pub fn add4<P: Sample>(
    (out, stride): (&mut [P], usize),
    c: &mut [i32; 16],
    single: bool,
    max: i32,
) {
    if single {
        flat::<P, 4>(out, stride, c[0], max);
        c[0] = 0;
        return;
    }
    let rows: [[i32; 4]; 4] = std::array::from_fn(|y| std::array::from_fn(|x| c[y * 4 + x]));
    *c = [0; 16];
    // Transposed first pass, so both passes run over columns.
    add(out, stride, &pass4(turn(pass4(turn(rows)))), max)
}
#[inline(always)]
fn pass8(a: [[i32; 8]; 8]) -> [[i32; 8]; 8] {
    let mut o = [[0; 8]; 8];
    for i in 0..8 {
        let [p0, p1, p2, p3, p4, p5, p6, p7]: [i32; 8] = std::array::from_fn(|k| a[k][i]);
        let (a0, a2) = (p0.wrapping_add(p4), p0.wrapping_sub(p4));
        let (a4, a6) = ((p2 >> 1).wrapping_sub(p6), p2.wrapping_add(p6 >> 1));
        let (b0, b2) = (a0.wrapping_add(a6), a2.wrapping_add(a4));
        let (b4, b6) = (a2.wrapping_sub(a4), a0.wrapping_sub(a6));
        let a1 = p5.wrapping_sub(p3).wrapping_sub(p7).wrapping_sub(p7 >> 1);
        let a3 = p1.wrapping_add(p7).wrapping_sub(p3).wrapping_sub(p3 >> 1);
        let a5 = p7.wrapping_sub(p1).wrapping_add(p5).wrapping_add(p5 >> 1);
        let a7 = p3.wrapping_add(p5).wrapping_add(p1).wrapping_add(p1 >> 1);
        let (b1, b7) = (a1.wrapping_add(a7 >> 2), a7.wrapping_sub(a1 >> 2));
        let (b3, b5) = (a3.wrapping_add(a5 >> 2), (a3 >> 2).wrapping_sub(a5));
        o[0][i] = b0.wrapping_add(b7);
        o[1][i] = b2.wrapping_add(b5);
        o[2][i] = b4.wrapping_add(b3);
        o[3][i] = b6.wrapping_add(b1);
        o[4][i] = b6.wrapping_sub(b1);
        o[5][i] = b4.wrapping_sub(b3);
        o[6][i] = b2.wrapping_sub(b5);
        o[7][i] = b0.wrapping_sub(b7)
    }
    o
}
pub fn add8<P: Sample>(
    (out, stride): (&mut [P], usize),
    c: &mut [i32; 64],
    single: bool,
    max: i32,
) {
    if single {
        flat::<P, 8>(out, stride, c[0], max);
        c[0] = 0;
        return;
    }
    let rows: [[i32; 8]; 8] = std::array::from_fn(|y| std::array::from_fn(|x| c[y * 8 + x]));
    *c = [0; 64];
    add(out, stride, &pass8(turn(pass8(turn(rows)))), max)
}
/// Transform a prediction for switching pictures.
pub fn forward4(p: &[i32; 16]) -> [i32; 16] {
    let mut a: [[i32; 4]; 4] = std::array::from_fn(|y| std::array::from_fn(|x| p[y * 4 + x]));
    for _ in 0..2 {
        a = turn(a);
        let mut o = [[0i32; 4]; 4];
        for i in 0..4 {
            let (e, f) = (a[0][i] + a[3][i], a[1][i] + a[2][i]);
            let (g, h) = (a[1][i] - a[2][i], a[0][i] - a[3][i]);
            o[0][i] = e + f;
            o[1][i] = 2 * h + g;
            o[2][i] = e - f;
            o[3][i] = h - 2 * g
        }
        a = o
    }
    std::array::from_fn(|i| a[i / 4][i % 4])
}
/// Write a block that needs no prediction.
pub fn inverse4<P: Sample>(out: &mut [P], stride: usize, c: &[i32; 16], max: i32) {
    for line in out.chunks_mut(stride).take(4) {
        line[..4].fill(P::default())
    }
    add4((out, stride), &mut c.clone(), false, max)
}
/// Luma DC values of an Intra 16x16 macroblock in raster order.
pub fn luma_dc(c: &[i32; 16], scale: i32) -> [i32; 16] {
    let mut a: [[i32; 4]; 4] = std::array::from_fn(|y| std::array::from_fn(|x| c[y * 4 + x]));
    for _ in 0..2 {
        a = turn(a);
        let mut o = [[0i32; 4]; 4];
        for i in 0..4 {
            let (e, f) = (a[0][i].wrapping_add(a[1][i]), a[0][i].wrapping_sub(a[1][i]));
            let (g, h) = (a[2][i].wrapping_add(a[3][i]), a[2][i].wrapping_sub(a[3][i]));
            o[0][i] = e.wrapping_add(g);
            o[1][i] = e.wrapping_sub(g);
            o[2][i] = f.wrapping_sub(h);
            o[3][i] = f.wrapping_add(h)
        }
        a = o
    }
    std::array::from_fn(|i| a[i / 4][i % 4].wrapping_mul(scale).wrapping_add(32) >> 6)
}
/// Chroma DC values in block order, two per row.
pub fn chroma_dc(c: &[i32; 8], scale: i32, tall: bool) -> [i32; 8] {
    let mut out = [0; 8];
    if !tall {
        return square_chroma(c, scale);
    }
    // The coefficient order follows a column-first scan of a 2x4 matrix.
    let m = [[c[0], c[2]], [c[1], c[5]], [c[3], c[6]], [c[4], c[7]]];
    let rows = m.map(|[a, b]| [a.wrapping_add(b), a.wrapping_sub(b)]);
    for x in 0..2 {
        let [a, b, d, e] = rows.map(|r| r[x]);
        for (y, v) in [
            a.wrapping_add(b).wrapping_add(d).wrapping_add(e),
            a.wrapping_add(b).wrapping_sub(d).wrapping_sub(e),
            a.wrapping_sub(b).wrapping_sub(d).wrapping_add(e),
            a.wrapping_sub(b).wrapping_add(d).wrapping_sub(e),
        ]
        .into_iter()
        .enumerate()
        {
            out[y * 2 + x] = v.wrapping_mul(scale).wrapping_add(32) >> 6
        }
    }
    out
}
fn square_chroma(c: &[i32; 8], scale: i32) -> [i32; 8] {
    let mut out = [0; 8];
    let (a, b) = (c[0].wrapping_add(c[1]), c[0].wrapping_sub(c[1]));
    let (d, e) = (c[2].wrapping_add(c[3]), c[2].wrapping_sub(c[3]));
    for (o, v) in out.iter_mut().zip([
        a.wrapping_add(d),
        b.wrapping_add(e),
        a.wrapping_sub(d),
        b.wrapping_sub(e),
    ]) {
        *o = v.wrapping_mul(scale) >> 5
    }
    out
}
/// Add an untransformed residual. Horizontal and vertical intra prediction
/// accumulate the residual along the prediction direction.
pub fn bypass<P: Sample>(
    (out, stride): (&mut [P], usize),
    (c, n): (&mut [i32], usize),
    direction: Option<bool>,
    max: i32,
) {
    match direction {
        Some(true) => {
            for i in n..n * n {
                c[i] = c[i].wrapping_add(c[i - n])
            }
        }
        Some(false) => {
            for i in 0..n * n {
                if i % n != 0 {
                    c[i] = c[i].wrapping_add(c[i - 1])
                }
            }
        }
        None => (),
    }
    for (line, row) in out.chunks_mut(stride).zip(c.chunks_exact_mut(n)) {
        for (p, v) in line.iter_mut().zip(row) {
            *p = P::clip(p.int().wrapping_add(*v), max);
            *v = 0
        }
    }
}
