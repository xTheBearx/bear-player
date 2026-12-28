use super::*;
const EXTRA: [&[u8]; 6] = [
    &[159],
    &[165, 145],
    &[173, 148, 140],
    &[176, 155, 140, 135],
    &[180, 157, 141, 134, 130],
    &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
];
const ZIG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const BAND: [usize; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];
fn block(
    r: &mut Bool,
    prob: &[u8],
    kind: usize,
    mut ctx: usize,
    q: [i32; 2],
    dc: i32,
) -> Option<([i32; 16], usize)> {
    let mut out = [0; 16];
    out[0] = dc;
    let mut zero = false;
    let mut coded = 0;
    for i in usize::from(kind == 0)..16 {
        let p = &prob[((kind * 8 + BAND[i]) * 3 + ctx) * 11..];
        if !zero && !r.bit(p[0])? {
            break;
        }
        zero = !r.bit(p[1])?;
        if zero {
            ctx = 0;
            continue;
        }
        coded = 1;
        let n = if !r.bit(p[2])? {
            1
        } else if !r.bit(p[3])? {
            if !r.bit(p[4])? {
                2
            } else {
                3 + r.bit(p[5])? as i32
            }
        } else {
            let k = if !r.bit(p[6])? {
                r.bit(p[7])? as usize
            } else {
                let big = r.bit(p[8])? as usize;
                2 + 2 * big + r.bit(p[9 + big])? as usize
            };
            let mut extra = 0;
            for &v in EXTRA[k] {
                extra = 2 * extra + r.bit(v)? as i32
            }
            [5, 7, 11, 19, 35, 67][k] + extra
        };
        ctx = n.min(2) as usize;
        out[ZIG[i]] = n * q[usize::from(i != 0)] * if r.flag()? { -1 } else { 1 }
    }
    Some((out, coded))
}
fn transform(mut t: [i32; 16], walsh: bool) -> [i32; 16] {
    for step in [4, 1] {
        for j in 0..4 {
            let p = j * (5 - step);
            let [a, b, c, d] = std::array::from_fn(|i| t[p + i * step]);
            let [u, v, w, x] = if walsh {
                [a + d, b + c, a - d, b - c]
            } else {
                let sin = |n: i32| ((n as i64 * 35468) >> 16) as i32;
                let cos = |n: i32| n + (((n as i64 * 20091) >> 16) as i32);
                [a + c, cos(b) + sin(d), a - c, sin(b) - cos(d)]
            };
            let out = if walsh {
                [u + v, w + x, u - v, w - x]
            } else {
                [u + v, w + x, w - x, u - v]
            };
            for (i, n) in out.into_iter().enumerate() {
                t[p + i * step] = if step == 1 {
                    (n + if walsh { 3 } else { 4 }) >> 3
                } else {
                    n
                }
            }
        }
    }
    t
}
#[derive(Default, Clone)]
pub(super) struct Edge([usize; 9]);
pub(super) fn reconstruct(
    r: &mut Bool,
    d: &Decoder,
    m: &Mb,
    above: &mut Edge,
    left: &mut Edge,
    q: i32,
    delta: [i32; 5],
) -> Option<([[i32; 16]; 24], bool)> {
    let mut out = [[0; 16]; 24];
    let mut any = false;
    let quant = |n: i32| (q + n).clamp(0, 127) as usize;
    let qy = [DC[quant(delta[0])], AC[quant(0)]];
    let q2 = [
        2 * DC[quant(delta[1])],
        (AC[quant(delta[2])] * 155 / 100).max(8),
    ];
    let quv = [DC[quant(delta[3])].min(132), AC[quant(delta[4])]];
    let mut ydc = [0; 16];
    let small = m.small();
    for j in usize::from(small)..25 {
        let (x, y, kind, scale, dc) = match j {
            0 => (8, 8, 1, q2, 0),
            1..=16 => (
                (j - 1) % 4,
                (j - 1) / 4,
                if small { 3 } else { 0 },
                qy,
                ydc[j - 1],
            ),
            _ => {
                let i = j - 17;
                let base = 4 + i / 4 * 2;
                (base + i % 2, base + i % 4 / 2, 2, quv, 0)
            }
        };
        let (c, nz) = if m.skip {
            ([0; 16], 0)
        } else {
            block(r, &d.probs, kind, above.0[x] + left.0[y], scale, dc)?
        };
        above.0[x] = nz;
        left.0[y] = nz;
        any |= nz != 0;
        if j == 0 {
            ydc = transform(c, true)
        } else {
            out[j - 1] = transform(c, false)
        }
    }
    Some((out, any))
}
