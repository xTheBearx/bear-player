// H.264 sections 9.2 and 8.5. 4x4 transform blocks, frame scan.
use crate::bits::Bits;
type Block = [i32; 16];
const SCAN: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

pub fn read(r: &mut Bits, nc: usize, max: usize) -> Option<(Block, usize)> {
    let book = if max == 4 {
        33
    } else {
        match nc {
            0..=1 => 29,
            2..=3 => 30,
            4..=7 => 31,
            _ => 32,
        }
    };
    let t = r.code(book)?;
    let n = t / 4;
    let trailing = t % 4;
    if n > max || trailing > n {
        return None;
    }
    let mut block = [0; 16];
    if n == 0 {
        return Some((block, 0));
    }
    let mut levels = [0i32; 16];
    let mut suffix = usize::from(n > 10 && trailing < 3);
    for i in 0..n {
        if i < trailing {
            levels[i] = if r.flag()? { -1 } else { 1 };
            continue;
        }
        let mut prefix = 0;
        while !r.flag()? {
            prefix += 1;
            if prefix > 19 {
                return None;
            }
        }
        let size = if prefix == 14 && suffix == 0 {
            4
        } else if prefix >= 15 {
            prefix - 3
        } else {
            suffix
        };
        let mut code = (prefix.min(15) << suffix) + r.get(size)?;
        if prefix >= 15 && suffix == 0 {
            code += 15
        }
        if prefix >= 16 {
            code += (1 << (prefix - 3)) - 4096
        }
        if i == trailing && trailing < 3 {
            code += 2
        }
        let abs = (code / 2 + 1) as i32;
        if abs > 32767 {
            return None;
        }
        levels[i] = if code & 1 == 0 { abs } else { -abs };
        suffix = suffix.max(1);
        if suffix < 6 && abs > 3 << (suffix - 1) {
            suffix += 1
        }
    }
    let mut zeros = if n == max {
        0
    } else {
        r.code((if max == 4 { 49 } else { 34 }) + n - 1)?
    };
    if n + zeros > max {
        return None;
    }
    for i in 0..n {
        let index = n - 1 - i + zeros;
        block[if max == 4 {
            index
        } else {
            SCAN[index + usize::from(max == 15)]
        }] = levels[i];
        if zeros != 0 && i + 1 < n {
            zeros = zeros.checked_sub(r.code(51 + zeros.min(7))?)?
        }
    }
    Some((block, n))
}
fn scale(q: usize, j: usize) -> i32 {
    let v = [
        [10, 13, 16],
        [11, 14, 18],
        [13, 16, 20],
        [14, 18, 23],
        [16, 20, 25],
        [18, 23, 29],
    ];
    v[q % 6][(j & 1) + (j >> 2 & 1)] << (q / 6)
}
fn transform(mut a: Block, hadamard: bool) -> Block {
    for _ in 0..2 {
        let mut t = [0; 16];
        for i in 0..4 {
            let [u, v, w, z] = [a[i * 4], a[i * 4 + 1], a[i * 4 + 2], a[i * 4 + 3]];
            let (a, b, c, d) = if hadamard {
                (u + z, v + w, v - w, u - z)
            } else {
                (u + w, u - w, (v >> 1) - z, v + (z >> 1))
            };
            t[i] = a + b;
            t[i + 4] = if hadamard { d + c } else { b + c };
            t[i + 8] = if hadamard { a - b } else { b - c };
            t[i + 12] = if hadamard { d - c } else { a - d };
            if !hadamard {
                t[i] = a + d
            }
        }
        a = t
    }
    a
}
pub fn dc(a: Block, q: usize, chroma: bool) -> Block {
    let mut b = [0; 16];
    if chroma {
        for i in 0usize..4 {
            let mut v = 0;
            for j in 0..4 {
                v += if (i & j as usize).count_ones() % 2 == 0 {
                    a[j]
                } else {
                    -a[j]
                }
            }
            b[i] = (v * scale(q, 0)) >> 1
        }
    } else {
        b = transform(a, true);
        for x in &mut b {
            *x = (((*x as i64) * scale(q, 0) as i64 + 2) >> 2) as i32
        }
    }
    b
}
pub fn inverse(mut a: Block, q: usize, dc: Option<i32>) -> Block {
    for j in 0..16 {
        a[j] *= scale(q, j)
    }
    if let Some(x) = dc {
        a[0] = x
    }
    if a.iter().any(|v| v.abs() > 100_000_000) {
        return [0; 16];
    }
    transform(a, false).map(|v| (v + 32) >> 6)
}
