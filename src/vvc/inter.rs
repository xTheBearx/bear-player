// Inter prediction.
use super::{unit::*, *};
impl Worker<'_> {
    pub fn inter_unit(&mut self, _u: &mut Cu, _skip: bool) -> Option<bool> {
        None
    }
    pub fn predict_unit(&mut self, _u: &Cu) {}
}
