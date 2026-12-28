// Palette mode, H.266 7.3.11.6 and 8.4.5.3.
use super::{unit::*, *};
/// Colours of earlier units.
#[derive(Clone, Default)]
pub struct Predictor {
    count: [usize; 2],
}
impl Worker<'_> {
    pub fn palette_unit(&mut self, _u: &mut Cu) -> Option<()> {
        None
    }
}
