//! Prediction, edge padding and intermediate samples for AV1 motion compensation.

/// Row length of predictions and masks.
pub(super) const ROW: usize = 128;
/// Largest reference area: twice the block size and the filter length.
pub(super) const EDGE: usize = 2 * ROW + 16;

pub struct Buffers {
    pub(super) pred: [[i16; ROW * ROW]; 2],
    /// A single prediction still to be blended.
    pub(super) single: [u16; ROW * ROW],
    pub(super) mask: [u8; ROW * ROW],
    pub(super) middle: [i16; EDGE * ROW],
    pub(super) edge: [u16; EDGE * EDGE],
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            pred: [[0; ROW * ROW]; 2],
            single: [0; ROW * ROW],
            mask: [0; ROW * ROW],
            middle: [0; EDGE * ROW],
            edge: [0; EDGE * EDGE],
        }
    }
}
