//! Hand off an NV12 or P010 texture between the decoder and SDL devices.
//! D3D11 forbids shader views of decoder arrays, so copy one visible slice
//! on the GPU. Only explicit readback requests use a staging resource.
use super::*;
use crate::hardware::sharing::{self, Layout, Transfer};
use std::os::windows::io::{AsHandle, BorrowedHandle};
use std::os::windows::io::{FromRawHandle, OwnedHandle};

const RESOURCE1: Guid = Guid(
    0x30961379,
    0x4609,
    0x4a41,
    [0x99, 0x8e, 0x54, 0xfe, 0x56, 0x7e, 0xe0, 0xc1],
);
const KEYED: Guid = Guid(
    0x9d8e1289,
    0xd7b3,
    0x465f,
    [0x81, 0x26, 0x25, 0x0e, 0x34, 0x9a, 0xf8, 0x5d],
);
type Size = (usize, usize);
type Texture = Arc<SharedTexture>;
pub(super) type Pool = Mutex<sharing::Pool<SharedTexture>>;

/// One unnamed, non-inheritable NT handle per texture. Keep the original
/// resource alive while any thread can borrow the handle.
pub struct SharedTexture {
    handle: OwnedHandle,
    producer: Mutex<Producer>,
}

struct Producer {
    texture: Object,
    keyed: Object,
    event: Object,
    key: u64,
}

fn share(texture: &Object) -> Option<OwnedHandle> {
    let mut raw = null_mut();
    // SAFETY: IDXGIResource1 creates an NT handle once. The successful
    // caller owns it. The other device only needs to read the texture.
    unsafe {
        let resource = face(texture, &RESOURCE1)?;
        good(call!(resource.0, 13, null() => *const c_void,
            0x80000000 => u32, null() => *const u16,
            &mut raw => *mut Pointer))?;
        if raw.is_null() || raw as isize == -1 {
            return None;
        }
        Some(OwnedHandle::from_raw_handle(raw))
    }
}

impl SharedTexture {
    pub fn handle(&self) -> BorrowedHandle<'_> {
        self.handle.as_handle()
    }

    fn new(card: &Card, layout: Layout) -> Option<Self> {
        let desc = layout.desc();
        let query = [0u32; 2]; // D3D11_QUERY_EVENT
        let device = card.device.0;
        // SAFETY: D3D11 copies the complete descriptors in these calls.
        unsafe {
            let texture = object(|out| {
                call!(device, 5, desc.as_ptr() => *const u32,
                    null() => *const c_void, out => *mut Pointer)
            })?;
            let keyed = face(&texture, &KEYED)?;
            let event = object(|out| {
                call!(device, 24, query.as_ptr() => *const u32,
                    out => *mut Pointer)
            })?;
            let handle = share(&texture)?;
            let state = Producer {
                texture,
                keyed,
                event,
                key: 0,
            };
            Some(Self {
                handle,
                producer: Mutex::new(state),
            })
        }
    }
}

impl Decoder {
    pub(super) fn share(&self, slot: usize, size: Size) -> Option<Texture> {
        self.views.get(slot)?;
        let layout = Layout::new(size, self.size, self.depth, self.format)?;
        let texture = self
            .shared
            .lock()
            .ok()?
            .lease(layout, || SharedTexture::new(&self.card, layout))?;
        let mut producer = texture.producer.lock().ok()?;
        let Producer {
            texture: target,
            keyed,
            event,
            key,
        } = &mut *producer;
        let transfer = Copy {
            decoder: self,
            slot: slot as u32,
            target,
            keyed,
            event,
            layout,
        };
        if !sharing::publish(key, &transfer) {
            self.shared.lock().ok()?.disable();
            return None;
        }
        drop(producer);
        Some(texture)
    }
}

struct Copy<'a> {
    decoder: &'a Decoder,
    slot: u32,
    target: &'a Object,
    keyed: &'a Object,
    event: &'a Object,
    layout: Layout,
}

impl Transfer for Copy<'_> {
    fn acquire(&self, key: u64) -> i32 {
        // SAFETY: IDXGIKeyedMutex. Only the decoder worker may wait.
        unsafe { call!(self.keyed.0, 8, key => u64, 50 => u32) }
    }

    fn copy(&self) -> bool {
        let card = &self.decoder.card;
        let source = self.decoder.pictures.0;
        let context = card.context.0;
        let rect = self.layout.region();
        let Ok(lock) = card.lock.lock() else {
            return false;
        };
        // SAFETY: the formats match. The box is even, within the source
        // slice, and the exact size of the single destination subresource.
        unsafe {
            call!(context, 46, self.target.0 => Pointer, 0 => u32, 0 => u32,
                0 => u32, 0 => u32, source => Pointer, self.slot => u32,
                rect.as_ptr() => *const u32; ());
            call!(context, 28, self.event.0 => Pointer; ());
            call!(context, 111; ());
        }
        drop(lock);
        completed(card, self.event)
    }

    fn release(&self, key: u64) -> i32 {
        // SAFETY: publish releases exactly once after a successful acquire.
        unsafe { call!(self.keyed.0, 9, key => u64) }
    }
}

fn completed(card: &Card, event: &Object) -> bool {
    // Confirm the copy on the worker before the UI makes its zero-wait
    // acquire. Never sleep while holding the immediate context lock.
    let start = Instant::now();
    loop {
        let Ok(lock) = card.lock.lock() else {
            return false;
        };
        // SAFETY: a null result with size zero only queries readiness.
        let status = unsafe {
            call!(card.context.0, 29, event.0 => Pointer,
                null_mut() => Pointer, 0 => u32, 1 => u32)
        };
        drop(lock);
        if status != 1 || start.elapsed() > Duration::from_millis(250) {
            return status == 0;
        }
        std::thread::sleep(Duration::from_micros(300));
    }
}
