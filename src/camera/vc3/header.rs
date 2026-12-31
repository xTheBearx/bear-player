//! VC-3 compression identifiers and picture header fields.
use super::number;
/// Width of a picture and size of its data, zero if any is possible, and the
/// tables used by one compression identifier.
pub(super) struct Kind {
    id: usize,
    w: usize,
    /// Bytes of one field or whole picture.
    unit: usize,
    /// Bytes for 255 macroblocks if the picture can have any size.
    rate: usize,
    interlaced: bool,
    pub(super) weights: [usize; 2],
    pub(super) dc: usize,
    pub(super) ac: usize,
    pub(super) run: usize,
}
const fn kind(
    id: usize,
    (w, unit, interlaced): (usize, usize, bool),
    weights: [usize; 2],
    [dc, ac, run]: [usize; 3],
) -> Kind {
    let any = w == 0;
    Kind {
        id,
        w,
        unit: if any { 0 } else { unit },
        rate: if any { unit } else { 0 },
        interlaced,
        weights,
        dc,
        ac,
        run,
    }
}
const KINDS: [Kind; 20] = [
    kind(1235, (1920, 917504, false), [0, 1], [0, 0, 0]),
    kind(1237, (1920, 606208, false), [2, 3], [1, 1, 1]),
    kind(1238, (1920, 917504, false), [4, 5], [1, 2, 2]),
    kind(1241, (1920, 458752, true), [6, 7], [0, 0, 0]),
    kind(1242, (1920, 303104, true), [8, 9], [1, 1, 1]),
    kind(1243, (1920, 458752, true), [10, 11], [1, 2, 2]),
    kind(1244, (1440, 303104, true), [18, 19], [1, 1, 1]),
    kind(1250, (1280, 458752, false), [12, 13], [0, 3, 3]),
    kind(1251, (1280, 458752, false), [14, 15], [1, 4, 3]),
    kind(1252, (1280, 303104, false), [16, 17], [1, 5, 3]),
    kind(1253, (1920, 188416, false), [2, 3], [1, 1, 1]),
    kind(1256, (1920, 1835008, false), [0, 0], [0, 0, 0]),
    kind(1258, (960, 212992, false), [16, 17], [1, 5, 3]),
    kind(1259, (1440, 417792, false), [2, 3], [1, 1, 1]),
    kind(1260, (1440, 417792, true), [18, 19], [1, 1, 1]),
    kind(1270, (0, 57344, false), [0, 0], [0, 0, 0]),
    kind(1271, (0, 28672, false), [6, 7], [0, 0, 0]),
    kind(1272, (0, 28672, false), [4, 5], [1, 2, 2]),
    kind(1273, (0, 18944, false), [2, 3], [1, 1, 1]),
    kind(1274, (0, 5888, false), [2, 3], [1, 1, 1]),
];
/// The header in front of a picture or field.
pub(crate) struct Head {
    pub(super) kind: &'static Kind,
    pub id: usize,
    pub w: usize,
    pub h: usize,
    pub depth: usize,
    /// All planes have full width.
    pub full: bool,
    /// The components are red, green and blue unless the macroblocks say that
    /// they were converted.
    pub(super) rgb: bool,
    pub interlaced: bool,
    /// This field has the lower lines.
    pub(super) lower: bool,
    /// Macroblocks can have their fields apart.
    pub(super) mixed: bool,
    pub(super) matrix: usize,
    pub(super) rows: usize,
    /// Where the compressed data begins.
    pub(super) body: usize,
    /// Bytes of the whole picture.
    pub size: usize,
}
/// Whether a picture may begin here.
pub(crate) fn begins(b: &[u8]) -> bool {
    let Some(b) = b.get(..6) else {
        return false;
    };
    let start = number(&b[..4]);
    b[5] & 0xf0 == 0
        && match b[4] {
            1 | 2 => start == 0x280,
            3 => (0x280..=0x2170).contains(&start) && start.is_multiple_of(4),
            _ => false,
        }
}

impl Kind {
    fn dimensions(&self, b: &[u8], interlaced: bool) -> Option<(usize, usize, usize)> {
        let word = |i: usize| number(&b[i..i + 2]) as usize;
        let (mut h, mut w) = (word(0x18), word(0x1a));
        let rows = word(0x16c);
        if interlaced && h.div_ceil(16) == rows {
            h *= 2
        }
        if self.w > 0 {
            // The header may tell the size before the picture was made narrower.
            w = self.w
        }
        if w == 0 || rows == 0 || rows << usize::from(interlaced) > h.div_ceil(16) {
            return None;
        }
        Some((w, h, rows))
    }
    fn size(&self, w: usize, h: usize) -> usize {
        if self.w > 0 {
            self.unit * if self.interlaced { 2 } else { 1 }
        } else {
            let blocks = h.div_ceil(16) * w.div_ceil(16);
            let size = blocks * self.rate / 255;
            ((size + 2048) / 4096 * 4096).max(8192)
        }
    }
}
fn format(b: &[u8]) -> Option<(usize, bool)> {
    let depth = match b[0x21] >> 5 {
        1 => 8,
        2 => 10,
        3 => 12,
        _ => return None,
    };
    let full = b[0x2c] & 64 != 0;
    if full && depth == 8 {
        return None;
    }
    Some((depth, full))
}
pub(crate) fn header(b: &[u8]) -> Option<Head> {
    let b = b.get(..0x170).filter(|b| begins(b))?;
    let id = number(&b[0x28..0x2c]) as usize;
    let kind = KINDS.iter().find(|k| k.id == id)?;
    let (depth, full) = format(b)?;
    let interlaced = b[5] & 2 != 0;
    let (w, h, rows) = kind.dimensions(b, interlaced)?;
    let body = if rows > 68 { 0x170 + rows * 4 } else { 0x280 };
    Some(Head {
        kind,
        id,
        w,
        h,
        depth,
        full,
        rgb: full && b[0x2c] & 1 != 0,
        interlaced,
        lower: b[5] & 1 != 0,
        mixed: b[6] & 32 != 0,
        matrix: [1, 9, 10, 2][(b[0x2c] >> 1 & 3) as usize],
        rows,
        body,
        size: kind.size(w, h),
    })
}
/// Name of a compression identifier as in the menus of editors.
pub(crate) fn name(id: usize) -> &'static str {
    match id {
        1270..=1274 => ["DNxHR 444", "DNxHR HQX", "DNxHR HQ", "DNxHR SQ", "DNxHR LB"][id - 1270],
        1235 | 1241 | 1250 => "DNxHD 220x",
        1238 | 1243 | 1251 => "DNxHD 220",
        1237 | 1242 | 1252 => "DNxHD 145",
        1253 => "DNxHD 36",
        1256 => "DNxHD 444",
        _ => "DNxHD 100",
    }
}

#[test]
fn interlaced_height_and_422_depth_checks() {
    let mut b = [0; 0x170];
    b[2..6].copy_from_slice(&[2, 128, 1, 2]);
    b[0x28..0x2c].copy_from_slice(&1241u32.to_be_bytes());
    b[0x21] = 0x20;
    b[0x19] = 32;
    b[0x16d] = 2;
    let h = header(&b).unwrap();
    assert_eq!((h.w, h.h, h.size), (1920, 64, 917504));
    b[0x2c] = 64;
    assert!(header(&b).is_none());
    b[0x21] = 0x40;
    assert_eq!(header(&b).unwrap().depth, 10);
    b[0x16d] = 3;
    assert!(header(&b).is_none());
}
