// HEVC normative initial probability parameters, ITU-T H.265 Tables 9-5 to 9-31.
pub const SAOM: usize = 0;
pub const SAOT: usize = 1;
pub const SPLIT: usize = 2;
pub const LOSS: usize = 5;
pub const SKIP: usize = 6;
pub const PRED: usize = 9;
pub const PART: usize = 10;
pub const PREV: usize = 14;
pub const UV: usize = 15;
pub const ROOT: usize = 16;
pub const MERGE: usize = 17;
pub const MERGEI: usize = 18;
pub const IDC: usize = 19;
pub const REF: usize = 24;
pub const MVP: usize = 26;
pub const TSPLIT: usize = 27;
pub const LUMA: usize = 30;
pub const CHROMA: usize = 32;
pub const MVD: usize = 36;
pub const QP: usize = 38;
pub const TSKIP: usize = 40;
pub const LASTX: usize = 42;
pub const LASTY: usize = 60;
pub const GROUP: usize = 78;
pub const SIG: usize = 82;
pub const GT1: usize = 124;
pub const GT2: usize = 148;
// Contexts added by the range extensions and the fifth chroma flag context.
pub const DEEP: usize = 154;
pub const SIGSKIP: usize = 155;
pub const RDPCM: usize = 157;
pub const RDPCMDIR: usize = 159;
pub const RES: usize = 161;
pub const RESSIGN: usize = 169;
pub const UVQP: usize = 171;
pub const UVQPI: usize = 172;
pub const COUNT: usize = 173;
const EXTRA: [[u8; 19]; 3] = {
    let mut v = [[154; 19]; 3];
    let mut i = 0;
    while i < 3 {
        v[i][1] = if i == 0 { 141 } else { 140 };
        v[i][2] = if i == 0 { 111 } else { 140 };
        let mut j = 3;
        while j < 7 {
            v[i][j] = 139;
            j += 1
        }
        i += 1
    }
    v
};
// Use Table 9-29 from the 01/2026 edition for sig_coeff_flag.
// B-slice 4x4 luma context 7 is 63. The 04/2013 edition lists 107,
// which desynchronizes CABAC when this context is first encountered.
pub const INIT: [[u8; 154]; 3] = [
    [
        153, 200, 139, 141, 157, 154, 154, 154, 154, 154, 184, 154, 154, 154, 184, 63, 154, 154,
        154, 154, 154, 154, 154, 154, 154, 154, 154, 153, 138, 138, 111, 141, 94, 138, 182, 154,
        154, 154, 154, 154, 139, 139, 110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143,
        127, 111, 79, 108, 123, 63, 110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143,
        127, 111, 79, 108, 123, 63, 91, 171, 134, 141, 111, 111, 125, 110, 110, 94, 124, 108, 124,
        107, 125, 141, 179, 153, 125, 107, 125, 141, 179, 153, 125, 107, 125, 141, 179, 153, 125,
        140, 139, 182, 182, 152, 136, 152, 136, 153, 136, 139, 111, 136, 139, 111, 140, 92, 137,
        138, 140, 152, 138, 139, 153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166, 182, 140,
        227, 122, 197, 138, 153, 136, 167, 152, 152,
    ],
    [
        153, 185, 107, 139, 126, 154, 197, 185, 201, 149, 154, 139, 154, 154, 154, 152, 79, 110,
        122, 95, 79, 63, 31, 31, 153, 153, 168, 124, 138, 94, 153, 111, 149, 107, 167, 154, 140,
        198, 154, 154, 139, 139, 125, 110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95,
        94, 108, 123, 108, 125, 110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94,
        108, 123, 108, 121, 140, 61, 154, 155, 154, 139, 153, 139, 123, 123, 63, 153, 166, 183,
        140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153,
        123, 123, 107, 121, 107, 121, 167, 151, 183, 140, 151, 183, 140, 154, 196, 196, 167, 154,
        152, 167, 182, 182, 134, 149, 136, 153, 121, 136, 137, 169, 194, 166, 167, 154, 167, 137,
        182, 107, 167, 91, 122, 107, 167,
    ],
    [
        153, 160, 107, 139, 126, 154, 197, 185, 201, 134, 154, 139, 154, 154, 183, 152, 79, 154,
        137, 95, 79, 63, 31, 31, 153, 153, 168, 224, 167, 122, 153, 111, 149, 92, 167, 154, 169,
        198, 154, 154, 139, 139, 125, 110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111,
        79, 108, 123, 93, 125, 110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79,
        108, 123, 93, 121, 140, 61, 154, 170, 154, 139, 153, 139, 123, 123, 63, 124, 166, 183, 140,
        136, 153, 154, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 138,
        138, 122, 121, 122, 121, 167, 151, 183, 140, 151, 183, 140, 154, 196, 167, 167, 154, 152,
        167, 182, 182, 134, 149, 136, 153, 121, 136, 122, 169, 208, 166, 167, 154, 152, 167, 182,
        107, 167, 91, 107, 107, 167,
    ],
];

/// Context states packed as twice the skew rank plus the likely bin.
pub fn initial(kind: usize, qp: i32) -> [u8; COUNT] {
    std::array::from_fn(|i| {
        let v = if i < DEEP {
            INIT[kind][i]
        } else {
            EXTRA[kind][i - DEEP]
        } as i32;
        let slope = (v >> 4) * 5 - 45;
        let offset = ((v & 15) << 3) - 16;
        let state = (((slope * qp.clamp(0, 51)) >> 4) + offset).clamp(1, 126);
        if state > 63 {
            2 * (127 - state) as u8 + 1
        } else {
            2 * state as u8
        }
    })
}
