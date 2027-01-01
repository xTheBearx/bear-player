// Build HEVC scaling matrices and diagonal scan orders.
use super::*;
/// Quantiser scaling matrices, H.265 7.3.4 and 7.4.5, by transform size and
/// then by matrix. Matrices 0 to 2 are for intra blocks.
#[derive(Clone)]
pub struct Scaling(pub [[Vec<u8>; 6]; 4]);
const INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];
const INTER: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20,
    20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];
type List = ([u8; 64], u8);
fn standard(size: usize, matrix: usize) -> List {
    (
        match (size, matrix) {
            (0, _) => [16; 64],
            (_, 0..=2) => INTRA,
            _ => INTER,
        },
        16,
    )
}
impl Default for Scaling {
    fn default() -> Self {
        Self::expand(&std::array::from_fn(|i| {
            std::array::from_fn(|j| standard(i, j))
        }))
    }
}
impl Scaling {
    pub fn parse(r: &mut Bits, format: usize) -> Option<Self> {
        let mut lists: [[List; 6]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|j| standard(i, j)));
        for (size, row) in lists.iter_mut().enumerate() {
            Self::read_row(r, size, row)?;
        } // Full resolution chroma reaches 32x32 and reuses the 16x16 lists.
        if format == 3 {
            for matrix in [1, 2, 4, 5] {
                lists[3][matrix] = lists[2][matrix]
            }
        }
        Some(Self::expand(&lists))
    }
    fn read_row(r: &mut Bits, size: usize, row: &mut [List; 6]) -> Option<()> {
        let step = if size == 3 { 3 } else { 1 };
        for matrix in (0..6).step_by(step) {
            if !r.flag()? {
                let delta = r.ue()?.checked_mul(step)?;
                row[matrix] = if delta == 0 {
                    standard(size, matrix)
                } else {
                    row[matrix.checked_sub(delta)?]
                };
                continue;
            }
            row[matrix] = custom_list(r, size)?;
        }
        Some(())
    }
    fn expand(lists: &[[List; 6]; 4]) -> Self {
        Self(std::array::from_fn(|size| {
            std::array::from_fn(|matrix| {
                let (list, dc) = &lists[size][matrix];
                let n = 4 << size;
                let side = if size == 0 { 4 } else { 8 };
                let mut grid = [0; 64];
                for (i, (x, y)) in diagonal(side).into_iter().enumerate() {
                    grid[y * side + x] = list[i]
                }
                let mut out: Vec<u8> = (0..n * n)
                    .map(|i| grid[i / n * side / n * side + i % n * side / n])
                    .collect();
                if size > 1 {
                    out[0] = *dc
                }
                out
            })
        }))
    }
}
fn custom_list(r: &mut Bits, size: usize) -> Option<List> {
    let mut next = 8;
    let mut dc = 16;
    if size > 1 {
        next = 8 + r.se()?;
        if !(1..=255).contains(&next) {
            return None;
        }
        dc = next as u8
    }
    let mut list = [16; 64];
    for v in &mut list[..if size == 0 { 16 } else { 64 }] {
        next = (next + r.se()?).rem_euclid(256);
        *v = next as u8
    }
    Some((list, dc))
}
/// Up-right diagonal scan, H.265 6.5.3.
pub fn diagonal(n: usize) -> Vec<(usize, usize)> {
    let mut v = Vec::with_capacity(n * n);
    for sum in 0..2 * n - 1 {
        for x in 0..=sum {
            if x < n && sum - x < n {
                v.push((x, sum - x))
            }
        }
    }
    v
}
#[cfg(test)]
fn custom_matrix(bits: &mut String, size: usize) {
    bits.push('1');
    // se(v) of 12 brings both the DC value and the list to 20.
    if size > 1 {
        bits.push_str("000011000");
        bits.push('1');
    } else {
        bits.push_str("000011000");
    }
    let n = if size == 0 { 16 } else { 64 };
    bits.push_str(&"1".repeat(n - 1));
}
#[test]
fn custom_and_predicted_scaling() {
    // First matrix at each size uses explicit deltas. Each remaining
    // matrix predicts from the immediately preceding one (ue(1)).
    let mut bits = String::new();
    let mut count = 0;
    for size in 0..4 {
        for matrix in 0..if size == 3 { 2 } else { 6 } {
            if matrix == 0 {
                custom_matrix(&mut bits, size);
            } else {
                bits.push_str("0010");
            }
            count += 1;
        }
    }
    assert_eq!(count, 20);
    while !bits.len().is_multiple_of(8) {
        bits.push('0')
    }
    check_lists(&bits)
}
#[cfg(test)]
fn check_lists(bits: &str) {
    let bytes: Vec<u8> = bits
        .as_bytes()
        .chunks(8)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap())
        .collect();
    let s = Scaling::parse(&mut Bits::new(&bytes), 3).unwrap();
    for size in &s.0 {
        for matrix in size {
            assert!(matrix.iter().all(|&v| v == 20))
        }
    }
    let s = Scaling::default();
    assert_eq!(s.0[1][0][63], 115);
    assert_eq!(s.0[3][3][1023], 91);
    assert_eq!(s.0[0][5], [16; 16]);
}
