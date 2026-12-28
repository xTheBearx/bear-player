//! Sample storage shared by all stages.

/// One colour plane. The buffer is larger than the picture so that blocks
/// crossing the right and bottom edges can be written whole.
#[derive(Clone, Default)]
pub struct Plane {
    pub data: Vec<u16>,
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}
impl Plane {
    /// Change the size, keeping the allocation. Old samples may remain.
    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.stride = w.next_multiple_of(128) + 32;
        self.data
            .resize(self.stride * (h.next_multiple_of(128) + 32), 0);
    }
    pub fn row(&self, y: usize) -> &[u16] {
        &self.data[y * self.stride..][..self.stride]
    }
    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride..][..self.stride]
    }
    /// Samples from a position to the end of the buffer.
    pub fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        &mut self.data[y * self.stride + x..]
    }
}
