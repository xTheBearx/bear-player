//! Describe decoded frames and block measurements without a playback dependency.

/// Decoder measurements for one 16 × 16 cell in a picture's inspection grid.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct BlockInfo {
    /// Quantisation parameter at the sampled block, in codec units.
    pub qp: i16,
    /// Horizontal and vertical motion in quarter pixels for each reference
    /// list. An unused list has no vector.
    pub motion: [Option<[i32; 2]>; 2],
    /// Large-block indicator from the AVC transform or HEVC coding depth.
    pub large: bool,
}
/// Per-picture decoder information collected when inspection is enabled.
#[derive(Clone, Debug)]
pub struct FrameInfo {
    /// Picture type such as I, P, B or IDR.
    pub kind: &'static str,
    /// Encoded picture size in bytes, or zero when unavailable.
    pub bytes: usize,
    /// Luma precision in bits per sample.
    pub depth: usize,
    /// Number of 16-pixel cells in a row of the coded grid.
    pub cols: usize,
    /// Left and top offsets of the visible picture in coded pixels.
    pub crop: [usize; 2],
    /// Row-major cell samples. Some interlaced pictures omit the grid.
    pub blocks: Vec<BlockInfo>,
}
