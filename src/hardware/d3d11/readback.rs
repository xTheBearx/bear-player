//! Stage a hardware frame in CPU memory when sharing is unavailable.
use super::*;

impl Decoder {
    pub(super) fn readback(&self, slot: usize) -> Option<Reading> {
        let card = self.card.clone();
        let _guard = card.lock.lock().unwrap();
        let old = self.copies.lock().unwrap().pop();
        let copy = match old {
            Some(c) => c,
            None => card.texture(self.size, 1, self.format, true)?,
        };
        // SAFETY: both textures have the same size and format. The card
        // copies after it has decoded, and must be told to begin.
        unsafe {
            call!(card.context.0, 46, copy.0 => Pointer, 0 => u32,
                0 => u32, 0 => u32, 0 => u32, self.pictures.0 => Pointer,
                slot as u32 => u32, null() => *const c_void; ());
            call!(card.context.0, 111; ());
        }
        let ([_, h], depth) = (self.size, self.depth);
        let copies = self.copies.clone();
        let device = card.clone();
        Some(Box::new(move || {
            let sheet = device.fetch(&copy, h as usize, depth);
            copies.lock().unwrap().push(copy);
            sheet
        }))
    }
}
impl Card {
    fn mapped(&self, copy: &Object) -> Option<Mapped> {
        let c = self.context.0;
        let mut m = Mapped {
            data: null(),
            row: 0,
            depth: 0,
        };
        let start = Instant::now();
        loop {
            let guard = self.lock.lock().unwrap();
            // SAFETY: Map writes the layout on success. DO_NOT_WAIT keeps
            // the context available to the decoder while the copy finishes.
            let done = unsafe {
                call!(c, 14, copy.0 => Pointer, 0 => u32, 1 => u32,
                    0x100000 => u32, &mut m => *mut Mapped)
            };
            drop(guard);
            if done != DRAWING || start.elapsed() > Duration::from_secs(3) {
                good(done)?;
                return Some(m);
            }
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    fn fetch(&self, copy: &Object, h: usize, depth: usize) -> Option<Sheet> {
        let m = self.mapped(copy)?;
        let stride = m.row as usize;
        let mut data = vec![0; stride * (h + h / 2)];
        // SAFETY: the mapped NV12 or P010 texture contains the full luma
        // rows followed by half as many interleaved chroma rows.
        unsafe {
            let dest = data.as_mut_ptr();
            std::ptr::copy_nonoverlapping(m.data, dest, data.len());
            let _guard = self.lock.lock().unwrap();
            call!(self.context.0, 15, copy.0 => Pointer, 0 => u32; ());
        }
        Some(Sheet {
            data,
            stride,
            chroma: stride * h,
            depth,
        })
    }
}
