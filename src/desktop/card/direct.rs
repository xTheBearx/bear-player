//! Draw leased NV12 and P010 surfaces through the existing colour shader.
use super::*;

impl Card {
    pub(in crate::desktop) fn import(
        &mut self,
        c: &WindowCanvas,
        frame: &bear_player::DirectFrame,
        size: (usize, usize),
    ) -> Result<(), String> {
        if frame.size() != size {
            return Err("Unexpected video surface size".into());
        }
        flush(c)?;
        let planes = frame.planes();
        let mut uniforms = values(&planes.recipe(), planes, size.0, size.1);
        semiplanar(&mut uniforms, frame.depth());
        #[cfg(target_os = "linux")]
        self.device.import(frame.buffers())?;
        #[cfg(windows)]
        match &mut self.device {
            Device::Eleven(device) => device.import(frame)?,
            Device::Nine(_) => return Err("Sharing requires D3D11".into()),
        }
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
        #[cfg(windows)]
        if let Device::Eleven(device) = &mut self.device {
            device.release_shared();
        }
        self.loaded = None;
        true
    }

    pub(in crate::desktop) fn shared(&self) -> bool {
        self.loaded.as_ref().is_some_and(|v| v.direct.is_some())
    }
}

fn semiplanar(uniforms: &mut [[f32; 4]; 6], depth: usize) {
    uniforms[4][3] = -1.;
    if depth == 10 {
        // P010 stores its ten bits at the top of a normalized 16-bit
        // sample. The ordinary planar shader expects low-aligned samples.
        for row in &mut uniforms[..3] {
            for weight in &mut row[..3] {
                *weight /= 64.;
            }
        }
    }
}

#[test]
fn p010_preserves_limited_range_bias_and_hdr_controls() {
    let original = [[1., 2., 3., -0.5]; 6];
    for depth in [8, 10] {
        let mut params = original;
        semiplanar(&mut params, depth);
        let scale = if depth == 10 { 64. } else { 1. };
        for row in &params[..3] {
            for i in 0..3 {
                assert_eq!(row[i] * scale, original[0][i]);
            }
            assert_eq!(row[3], -0.5);
        }
        assert_eq!(params[3], original[3]);
        assert_eq!(params[4], [1., 2., 3., -1.]);
        assert_eq!(params[5], original[5]);
    }
}
