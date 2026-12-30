// Shared WMV scan orders and the VC-1 decoder.
#[path = "vc1/mod.rs"]
pub(crate) mod vc1;
// Scan orders of Windows Media Video 7 and 8, which VC-1 uses as well. The
// decoder of the older versions is part of the MPEG-4 family.
use crate::bits::Bits;
use crate::mpeg4::tables::{WMV_FROM_ABOVE, WMV_FROM_LEFT, WMV_INTER, WMV_INTRA};
const fn wide(scan: [u8; 64]) -> [usize; 64] {
    let mut out = [0; 64];
    let mut i = 0;
    while i < 64 {
        out[i] = scan[i] as usize;
        i += 1
    }
    out
}
const SCAN: [usize; 64] = wide(WMV_INTRA);
const FROM_LEFT: [usize; 64] = wide(WMV_FROM_LEFT);
const FROM_TOP: [usize; 64] = wide(WMV_FROM_ABOVE);
const INTER: [usize; 64] = wide(WMV_INTER);
