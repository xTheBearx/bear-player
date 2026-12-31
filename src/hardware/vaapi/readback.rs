//! Wait for a decoded surface and copy its mapped image before releasing it.
use super::*;

impl Display {
    fn image(&self, surface: u32, wide: bool, (w, h): (usize, usize)) -> Option<Image> {
        let (l, d) = (&self.library, self.display);
        // SAFETY: the display lock is held and the surface is kept alive by the read.
        unsafe {
            let kind = Kind {
                code: code(wide),
                order: 1,
                bits: if wide { 24 } else { 12 },
                depth: 0,
                masks: [0; 4],
                reserved: [0; 4],
            };
            let mut image: Image = std::mem::zeroed();
            let mut fine = (l.create_image)(d, &kind, w as c_int, h as c_int, &mut image) == 0;
            if fine {
                let (w, h) = (w as c_uint, h as c_uint);
                fine = (l.get_image)(d, surface, 0, 0, w, h, image.id) == 0;
                if !fine {
                    (l.destroy_image)(d, image.id);
                }
            }
            if !fine && (l.derive_image)(d, surface, &mut image) != 0 {
                return None;
            }
            Some(image)
        }
    }
    pub(super) fn read(
        &self,
        surface: u32,
        (wide, depth): (bool, usize),
        size: (usize, usize),
    ) -> Option<Sheet> {
        let (l, d) = (&self.library, self.display);
        // SAFETY: the caller keeps the surface. Unmap precedes destroying the image.
        unsafe {
            // This also tells when decoding failed.
            if (l.sync)(d, surface) != 0 {
                return None;
            }
            let guard = self.lock.lock().unwrap();
            let image = self.image(surface, wide, size)?;
            let mut data = null_mut();
            let mapped = (l.map)(d, image.buffer, &mut data) == 0;
            drop(guard);
            let sheet = mapped.then(|| sheet(&image, data.cast(), (wide, depth), size.1));
            let _guard = self.lock.lock().unwrap();
            if mapped {
                (l.unmap)(d, image.buffer);
            }
            (l.destroy_image)(d, image.id);
            sheet?
        }
    }
}
/// Copy an image.
/// # Safety
/// `data` must be the memory of the image.
unsafe fn sheet(
    m: &Image,
    data: *const u8,
    (wide, depth): (bool, usize),
    h: usize,
) -> Option<Sheet> {
    let [stride, second, _] = m.pitches.map(|v| v as usize);
    let [luma, chroma, _] = m.offsets.map(|v| v as usize);
    let rows = h.div_ceil(2);
    let fits = chroma + rows * stride <= m.size as usize && luma + h * stride <= chroma;
    if m.kind.code != code(wide) || m.planes != 2 || stride != second || !fits {
        return None;
    }
    let n = chroma + rows * stride - luma;
    let mut out = vec![0; n];
    // SAFETY: the sizes were compared above.
    unsafe { copy(data.add(luma), &mut out) }
    Some(Sheet {
        data: out,
        stride,
        chroma: chroma - luma,
        depth,
    })
}
/// Copy from memory which may be slow to read in small pieces.
/// # Safety
/// `from` must have as many bytes as `to`.
unsafe fn copy(from: *const u8, to: &mut [u8]) {
    #[cfg(not(target_arch = "x86_64"))]
    let at = 0;
    #[cfg(target_arch = "x86_64")]
    let mut at = 0;
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        // SAFETY: checked.
        at = unsafe { stream(from, to) }
    }
    // SAFETY: what the function above has left.
    unsafe { std::ptr::copy_nonoverlapping(from.add(at), to.as_mut_ptr().add(at), to.len() - at) }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn stream(from: *const u8, to: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let mut at = 0;
    if !from.addr().is_multiple_of(16) {
        return 0;
    }
    // SAFETY: within both pieces of memory, the first of which is aligned.
    unsafe {
        while at + 64 <= to.len() {
            let v: [__m128i; 4] =
                std::array::from_fn(|i| _mm_stream_load_si128(from.add(at + 16 * i).cast()));
            for (i, v) in v.into_iter().enumerate() {
                _mm_storeu_si128(to.as_mut_ptr().add(at + 16 * i).cast(), v)
            }
            at += 64
        }
    }
    at
}
