//! Known AV1 key picture and quantized sample results.
use super::*;

/// Samples of the first reference up to its coded size.
fn coded(d: &Decoder) -> Vec<u16> {
    let f = d.refs[0].as_ref().unwrap();
    let (w, h) = (f.header.mi_cols * 4, f.header.mi_rows * 4);
    let mut out = vec![];
    let planes = f.planes.each_ref().map(Plane::view);
    for (p, s) in planes.iter().zip([1, 2, 2]) {
        for y in 0..h / s {
            out.extend(&p.row(y)[..w / s]);
        }
    }
    out
}
// Native-plane checksums from FFmpeg decoding libaom key frames with
// horizontal, vertical and two-dimensional gradients, including chroma.

const GRADIENTS: &[(&[u8], u64)] = &[
    // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
    (
        &[
            18, 0, 10, 11, 0, 0, 0, 3, 188, 252, 249, 181, 242, 128, 128, 50, 84, 16, 0, 140, 128,
            0, 0, 144, 0, 0, 10, 208, 126, 228, 18, 174, 147, 80, 237, 109, 12, 217, 54, 82, 222,
            252, 149, 120, 105, 114, 36, 147, 160, 166, 55, 121, 82, 199, 173, 251, 209, 82, 95,
            184, 217, 210, 92, 207, 125, 149, 107, 210, 115, 89, 162, 196, 176, 246, 160, 192, 122,
            208, 88, 30, 104, 210, 214, 115, 101, 79, 219, 216, 129, 76, 22, 77, 184, 185, 55, 225,
            129, 172, 201, 161, 61,
        ],
        11609026815676179529u64,
    ),
    // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
    (
        &[
            18, 0, 10, 10, 0, 0, 0, 3, 53, 251, 230, 215, 200, 2, 50, 49, 16, 0, 140, 128, 8, 32,
            0, 9, 2, 0, 10, 208, 126, 228, 19, 240, 158, 107, 72, 122, 77, 237, 183, 76, 151, 13,
            222, 0, 197, 28, 222, 254, 6, 30, 227, 155, 141, 30, 152, 127, 4, 159, 27, 182, 131,
            11, 126, 216, 173,
        ],
        699904422510158270u64,
    ),
    (
        &[
            18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 32, 8, 50, 15, 20, 0, 44, 128, 0, 0, 144,
            0, 0, 19, 42, 157, 71, 215, 239,
        ],
        18115708821640548608u64,
    ),
    (
        &[
            18, 0, 10, 10, 0, 0, 0, 3, 55, 255, 230, 215, 202, 2, 50, 32, 20, 0, 35, 32, 2, 8, 0,
            2, 75, 0, 0, 15, 38, 246, 2, 80, 130, 211, 87, 254, 218, 124, 38, 139, 92, 244, 79,
            148, 13, 240, 124, 24,
        ],
        6405817099208377213u64,
    ),
    (
        &[
            18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 15, 16, 0, 208, 0, 0, 2,
            128, 0, 0, 19, 176, 107, 142, 19, 64,
        ],
        11937064026927843520u64,
    ),
    (
        &[
            18, 0, 10, 10, 0, 0, 0, 2, 39, 254, 109, 124, 128, 32, 50, 17, 20, 0, 44, 128, 0, 0,
            144, 0, 0, 2, 142, 241, 28, 115, 110, 87, 32,
        ],
        15449820364831793952u64,
    ),
    (
        &[
            18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 40, 8, 50, 22, 20, 0, 44, 128, 0, 0, 146,
            192, 0, 15, 38, 246, 2, 80, 130, 104, 17, 4, 186, 117, 18, 236,
        ],
        15665679691958882812u64,
    ),
    (
        &[
            18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 22, 16, 0, 178, 0, 0, 2, 64,
            0, 0, 10, 208, 126, 228, 18, 18, 3, 9, 190, 158, 222, 130, 32,
        ],
        18211942408957340864u64,
    ),
];
#[test]
fn quantized_ac_samples() {
    for &(packet, expected) in GRADIENTS {
        let mut d = Decoder::default();
        d.packet(&mut Media::default(), packet).unwrap();
        let samples = coded(&d);
        assert_eq!(
            samples
                .iter()
                .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
            expected
        );
    }
}
// libaom 12-bit 128x128 CRF 12, 25 and 50. Compare the native
// reference samples against FFmpeg before conversion to 8-bit RGB.

const FILTERED: &[(&[u8], u64)] = &[
    (
        &[
            18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 21, 16, 0, 134, 0, 0,
            0, 128, 11, 128, 0, 226, 56, 129, 214, 66, 123, 227, 106, 119, 155, 202,
        ],
        10332282709355786209u64,
    ),
    (
        &[
            18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 22, 16, 0, 140, 128, 2,
            8, 1, 9, 0, 184, 3, 186, 29, 167, 193, 234, 185, 149, 198, 90, 3, 128,
        ],
        17790515502791556164u64,
    ),
    (
        &[
            18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 20, 16, 0, 153, 0, 2,
            8, 0, 139, 46, 184, 10, 1, 178, 169, 28, 180, 30, 66, 10, 64,
        ],
        7522998322765708859u64,
    ),
];
#[test]
fn filtered_key_pictures() {
    for &(packet, expected) in FILTERED {
        let mut d = Decoder::default();
        d.packet(&mut Media::default(), packet).unwrap();
        let samples = coded(&d);
        assert_eq!(samples.len(), 128 * 128 * 3 / 2);
        assert_eq!(
            samples
                .iter()
                .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
            expected
        );
    }
}
