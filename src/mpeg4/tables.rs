//! Numbers that the formats prescribe.
use crate::bits::Lookup;
use std::sync::LazyLock;

macro_rules! books {
    ($($(#[$meta:meta])* $name:ident = $n:expr;)*) => {$(
        $(#[$meta])*
        pub static $name: LazyLock<Lookup> = LazyLock::new(|| Lookup::book($n));
    )*};
}
books! {
    /// Macroblock type and coded chroma blocks. Bits: 1 and 2 chroma, 4 new
    /// quantiser.
    INTRA_TYPE = 130;
    /// Bits: 1 and 2 chroma, 4 intra, 8 new quantiser, 16 four vectors.
    INTER_TYPE = 131;
    /// Coded luma blocks.
    LUMA = 132;
    VECTOR = 133;
    H263_B_TYPE = 134;
    H263_B_CHROMA = 135;
    B_TYPE = 136;
    LENGTH = 148;
    INTRA_CODES = 144;
    INTER_CODES = 101;
    ADVANCED = 145;
    INTER_REVERSIBLE = 146;
    INTRA_REVERSIBLE = 147;
    /// Coded blocks of intra macroblocks in MS-MPEG4 3 and later.
    CODED = 91;
    /// Coded chroma blocks and macroblock types of MS-MPEG4 2.
    SECOND_CHROMA = 141;
    SECOND_TYPE = 142;
    DIRECTION = 143;
}
macro_rules! lists {
    ($($(#[$meta:meta])* $name:ident: $n:literal = $list:expr;)*) => {$(
        $(#[$meta])*
        pub static $name: LazyLock<[Lookup; $n]> = LazyLock::new(|| $list.map(Lookup::book));
    )*};
}
lists! {
    /// DC values for luma and chroma in two versions. 119 has no code.
    MS_DC: 4 = [92, 93, 94, 95];
    SECOND_DC: 2 = [139, 140];
    /// Runs and levels for intra luma and for the rest in three versions.
    RUNS: 6 = [96, 97, 98, 99, 100, 101];
    /// Bits: 1 to 32 coded blocks, 64 intra.
    TYPES: 4 = [102, 103, 104, 105];
    /// Differences plus 32 with six bits each, or 4096 for others.
    VECTORS: 2 = [106, 107];
    /// Directions of the other intra pictures.
    X8_TURN: 6 = [149, 150, 151, 152, 153, 154];
    X8_DC: 16 = std::array::from_fn::<_, 16, _>(|i| 155 + i);
    X8_RUNS: 32 = std::array::from_fn::<_, 32, _>(|i| 171 + i);
}
/// Sizes of DC differences of luma and chroma.
pub static DC: LazyLock<[Lookup; 2]> = LazyLock::new(|| [137, 138].map(Lookup::book));

pub const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// For blocks predicted from above and from the left.
pub const FROM_ABOVE: [u8; 64] = [
    0, 1, 2, 3, 8, 9, 16, 17, 10, 11, 4, 5, 6, 7, 15, 14, 13, 12, 19, 18, 24, 25, 32, 33, 26, 27,
    20, 21, 22, 23, 28, 29, 30, 31, 34, 35, 40, 41, 48, 49, 42, 43, 36, 37, 38, 39, 44, 45, 46, 47,
    50, 51, 56, 57, 58, 59, 52, 53, 54, 55, 60, 61, 62, 63,
];
pub const FROM_LEFT: [u8; 64] = [
    0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49, 41, 33, 26, 18, 3, 11, 4, 12, 19,
    27, 34, 42, 50, 58, 35, 43, 51, 59, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 52, 60, 37, 45, 53,
    61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
];
pub const INTRA_MATRIX: [i32; 64] = [
    8, 17, 18, 19, 21, 23, 25, 27, 17, 18, 19, 21, 23, 25, 27, 28, 20, 21, 22, 23, 24, 26, 28, 30,
    21, 22, 23, 24, 26, 28, 30, 32, 22, 23, 24, 26, 28, 30, 32, 35, 23, 24, 26, 28, 30, 32, 35, 38,
    25, 26, 28, 30, 32, 35, 38, 41, 27, 28, 30, 32, 35, 38, 41, 45,
];
pub const INTER_MATRIX: [i32; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23, 17, 18, 19, 20, 21, 22, 23, 24, 18, 19, 20, 21, 22, 23, 24, 25,
    19, 20, 21, 22, 23, 24, 26, 27, 20, 21, 22, 23, 25, 26, 27, 28, 21, 22, 23, 24, 26, 27, 28, 30,
    22, 23, 24, 26, 27, 28, 30, 31, 23, 24, 25, 27, 28, 30, 31, 33,
];
/// Steps of DC values for each quantiser.
pub const LUMA_DC: [u8; 32] = [
    0, 8, 8, 8, 8, 10, 12, 14, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
    34, 36, 38, 40, 42, 44, 46,
];
pub const CHROMA_DC: [u8; 32] = [
    0, 8, 8, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
    19, 20, 21, 22, 23, 24, 25,
];
/// Next quantisers with one more bit, by Annex T of H.263.
pub const NEARBY: [[u8; 32]; 2] = [
    [
        0, 3, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28,
    ],
    [
        0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 24, 25, 26, 27,
        28, 29, 30, 31, 31, 31, 26,
    ],
];
/// Quantisers of chroma with Annex T.
pub const CHROMA_QUANT: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 6, 7, 8, 9, 9, 10, 10, 11, 11, 12, 12, 12, 13, 13, 13, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15,
];
/// Strength of the filter between blocks.
pub const STRENGTH: [i32; 32] = [
    0, 1, 1, 2, 2, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 10, 11, 11, 11,
    12, 12, 12,
];
/// Steps of DC values in MS-MPEG4 3.
pub const OLD_LUMA_DC: [u8; 32] = [
    0, 8, 8, 8, 8, 10, 12, 14, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
    33, 34, 35, 36, 37, 38, 39,
];
pub const WMV_INTRA: [u8; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 33, 48, 26, 19, 12, 5, 6, 13, 20, 27,
    34, 41, 56, 49, 57, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 50, 58, 51, 59, 44, 37, 30, 23,
    31, 38, 45, 52, 60, 53, 61, 46, 39, 47, 54, 62, 55, 63,
];
pub const WMV_FROM_LEFT: [u8; 64] = [
    0, 8, 16, 1, 24, 32, 40, 9, 2, 3, 10, 17, 25, 48, 56, 41, 33, 26, 18, 11, 4, 5, 12, 19, 27, 34,
    49, 57, 50, 42, 35, 28, 20, 13, 6, 7, 14, 21, 29, 36, 43, 51, 58, 59, 52, 44, 37, 30, 22, 15,
    23, 31, 38, 45, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
];
pub const WMV_FROM_ABOVE: [u8; 64] = [
    0, 1, 8, 2, 3, 9, 16, 24, 17, 10, 4, 5, 11, 18, 25, 32, 40, 48, 33, 26, 19, 12, 6, 7, 13, 20,
    27, 34, 41, 56, 49, 57, 42, 35, 28, 21, 14, 15, 22, 29, 36, 43, 50, 58, 51, 44, 37, 30, 23, 31,
    38, 45, 52, 59, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
];
pub const WMV_INTER: [u8; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 48, 56, 41, 33, 26, 19, 12, 5, 6, 13,
    20, 27, 34, 49, 57, 58, 50, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 51, 59, 60, 52, 44, 37,
    30, 23, 31, 38, 45, 53, 61, 62, 54, 46, 39, 47, 55, 63,
];
/// For halves of blocks, whose places after 32 are not used.
pub const WIDE: [u8; 64] = [
    0, 1, 2, 8, 3, 9, 10, 16, 4, 11, 17, 24, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28, 14, 22,
    29, 7, 30, 15, 23, 31, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0,
];
pub const TALL: [u8; 64] = [
    0, 8, 1, 16, 9, 24, 17, 2, 32, 10, 25, 40, 18, 48, 33, 26, 56, 41, 34, 3, 49, 57, 11, 42, 19,
    50, 27, 58, 35, 43, 51, 59, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
