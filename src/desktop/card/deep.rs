//! Upload native RGBA16 without constructing an intermediate RGB bitmap.
use super::*;

fn native_pq(c: &WindowCanvas) -> bool {
    let hdr = std::env::var_os("BEAR_HDR10");
    if c.info().name != "opengl" || hdr.as_deref() != Some("1".as_ref()) {
        return false;
    }
    let attrs = c.window().subsystem().gl_attr();
    [attrs.red_size(), attrs.green_size(), attrs.blue_size()]
        .iter()
        .all(|b| *b >= 10)
}

fn controls(transfer: Option<&str>, passthrough: bool) -> [[f32; 4]; 6] {
    let mut params = [[0.; 4]; 6];
    let hlg = transfer == Some("BT.2020 HLG");
    let convert = hlg || (transfer == Some("BT.2020 PQ") && !passthrough);
    params[3] = [0.2627, 0.6780, 0.0593, 0.];
    params[4] = [convert as u8 as f32, hlg as u8 as f32, 1., 1.];
    params
}

fn deep_samples(m: &Playback) -> Result<&[u16], String> {
    let (w, h) = (m.source.w, m.source.h);
    let samples = &m
        .output
        .photo
        .as_ref()
        .ok_or("Missing deep samples")?
        .rgba16;
    if !valid(w, h, samples.len()) {
        return Err("Invalid image geometry".into());
    }
    Ok(samples)
}
fn deep_controls(m: &Playback, c: &WindowCanvas) -> [[f32; 4]; 6] {
    let hdr = m
        .source
        .photo_info
        .iter()
        .find(|s| s.starts_with("BT.2020 "));
    controls(hdr.map(String::as_str), native_pq(c))
}
impl Card {
    pub(in crate::desktop) fn deep(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.planes.is_none())
    }

    pub(in crate::desktop) fn load_deep(
        &mut self,
        c: &WindowCanvas,
        m: &Playback,
    ) -> Result<(), String> {
        let (w, h) = (m.source.w, m.source.h);
        let samples = deep_samples(m)?;
        #[cfg(windows)]
        if matches!(self.device, Device::Nine(_)) {
            return Err("Needs Direct3D 11".into());
        }
        flush(c)?;
        let values = deep_controls(m, c);
        let matches = |l: &Loaded| l.size == (w, h) && l.planes.is_none();
        let same = self.loaded.as_ref().is_some_and(matches);
        let bytes = sample_bytes(samples);
        self.device.load(bytes, &[(0, w, h)], 8, same)?;
        self.loaded = Some(Loaded {
            size: (w, h),
            planes: None,
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
            values,
        });
        Ok(())
    }
}

fn sample_bytes(samples: &[u16]) -> &[u8] {
    let len = std::mem::size_of_val(samples);
    // SAFETY: u16 has no padding. The borrow cannot outlive samples.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast(), len) }
}

fn valid(w: usize, h: usize, n: usize) -> bool {
    w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h * 4 == n
}

#[test]
fn only_explicit_ten_bit_pq_can_bypass_tone_mapping() {
    assert_eq!(controls(None, false)[4], [0., 0., 1., 1.]);
    assert_eq!(controls(Some("BT.2020 PQ"), false)[4][0], 1.);
    assert_eq!(controls(Some("BT.2020 PQ"), true)[4][0], 0.);
    assert_eq!(controls(Some("BT.2020 HLG"), true)[4], [1.; 4]);
    assert!(!valid(usize::MAX, 1, 4));
    assert!(!valid(1, 1, 3));
    assert!(valid(1, 1, 4));
}
