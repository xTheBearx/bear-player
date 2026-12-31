//! Import a leased NV12 decoder surface into the existing colour shader.
use super::*;

impl Card {
    pub(in crate::desktop) fn import(
        &mut self,
        c: &WindowCanvas,
        frame: &bear_player::DirectFrame,
        size: (usize, usize),
    ) -> Result<(), String> {
        let plane = &frame.buffers()[0];
        if (plane.width as usize, plane.height as usize) != size {
            return Err("Unexpected video surface size".into());
        }
        flush(c)?;
        let planes = frame.planes();
        let mut uniforms = values(&planes.recipe(), planes, size.0, size.1);
        uniforms[4][3] = -1.;
        self.device.import(frame.buffers())?;
        self.loaded = Some(Loaded {
            size,
            planes: Some(planes),
            values: uniforms,
            direct: Some(frame.clone()),
        });
        Ok(())
    }

    pub(in crate::desktop) fn release_shared(&mut self) -> bool {
        if !self.shared() {
            return false;
        }
        self.loaded = None;
        true
    }

    pub(in crate::desktop) fn shared(&self) -> bool {
        self.loaded.as_ref().is_some_and(|v| v.direct.is_some())
    }
}
