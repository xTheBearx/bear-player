//! Reconstructed reference lines shared by directional and matrix prediction.

/// Longest row of neighbours: two blocks, reference lines and what wide
/// angles read past the end.
pub(super) const LONG: usize = 208;
/// Neighbours of a block. Both rows start with the corner and those of
/// reference line `line` with samples beyond it.
#[derive(Clone)]
pub struct Border {
    pub left: [u16; LONG],
    pub top: [u16; LONG],
    pub line: usize,
}
impl Default for Border {
    fn default() -> Self {
        Self {
            left: [0; LONG],
            top: [0; LONG],
            line: 0,
        }
    }
}
