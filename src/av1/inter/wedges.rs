//! Wedge mask construction by block shape, sign and index.
use super::*;

type Wedges = Vec<[[Vec<u8>; 16]; 2]>;

const N: usize = 64;
fn master_masks() -> Vec<[[u8; N]; N]> {
    let mut master = vec![[[0u8; N]; N]; 6];
    for i in 0..N {
        for j in 0..N {
            let shift = 16 - (i / 2) as i32 - (i & 1) as i32;
            let at = (j as i32 - shift).clamp(0, 63) as usize;
            let v = if i & 1 == 0 {
                WEDGE_EVEN[at]
            } else {
                WEDGE_ODD[at]
            };
            master[3][i][j] = v;
            master[2][j][i] = v;
            master[4][i][N - 1 - j] = 64 - v;
            master[5][N - 1 - j][i] = 64 - v;
            master[1][i][j] = WEDGE_VERTICAL[j];
            master[0][j][i] = WEDGE_VERTICAL[j];
        }
    }

    master
}
/// Wedge masks by block size, sign and index.
pub(super) static WEDGES: LazyLock<Wedges> = LazyLock::new(|| {
    let master = master_masks();
    (0..22)
        .map(|size| {
            let mut out: [[Vec<u8>; 16]; 2] = Default::default();
            if WEDGE_BITS[size] == 0 {
                return out;
            }
            let (w, h) = (MI_W[size] as usize * 4, MI_H[size] as usize * 4);
            let shape = match h.cmp(&w) {
                std::cmp::Ordering::Greater => 0,
                std::cmp::Ordering::Less => 1,
                _ => 2,
            };
            for (i, code) in WEDGE_CODEBOOK[shape].iter().enumerate() {
                let m = &master[code[0] as usize];
                let x = 32 - ((code[1] as usize * w) >> 3);
                let y = 32 - ((code[2] as usize * h) >> 3);
                let sum: usize = m[y][x..x + w].iter().map(|&v| v as usize).sum::<usize>()
                    + (1..h).map(|r| m[y + r][x] as usize).sum::<usize>();
                let average = (sum + (w + h - 1) / 2) / (w + h - 1);
                let flip = (average < 32) as usize;
                let mask: Vec<u8> = (y..y + h).flat_map(|r| m[r][x..x + w].to_vec()).collect();
                out[1 - flip][i] = mask.iter().map(|v| 64 - v).collect();
                out[flip][i] = mask;
            }
            out
        })
        .collect()
});

#[test]
fn opposite_masks_add_to_unity_for_each_shape() {
    for (size, [left, right]) in WEDGES.iter().enumerate() {
        let area = (MI_W[size] as usize * 4) * (MI_H[size] as usize * 4);
        for (a, b) in left.iter().zip(right) {
            let expected = if WEDGE_BITS[size] == 0 { 0 } else { area };
            assert_eq!((a.len(), b.len()), (expected, expected));
            assert!(a.iter().zip(b).all(|(a, b)| a + b == 64));
        }
    }
}
