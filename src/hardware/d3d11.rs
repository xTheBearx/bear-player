//! Decoding with Direct3D 11 on Windows. The numbers of the methods and the
//! structures are those of d3d11.h and dxgi.h.
use super::{Buffer, Device, DmaBuffers, Format, Machine, Reading, Shape, Sheet};
mod shared;
use crate::com::{GetProcAddress, LoadLibraryExW, Object, Pointer};
use crate::com_call as call;
pub use shared::SharedTexture;
use std::ffi::{CStr, c_void};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Guid(u32, u16, u16, [u8; 8]);
const VIDEO_DEVICE: Guid = Guid(
    0x10ec4d5b,
    0x975a,
    0x4689,
    [0xb9, 0xe4, 0xd0, 0xaa, 0xc3, 0x0f, 0xe3, 0x33],
);
const VIDEO_CONTEXT: Guid = Guid(
    0x61f21c45,
    0x3c0e,
    0x4a74,
    [0x9c, 0xea, 0x67, 0x10, 0x0d, 0x9a, 0xd5, 0xe4],
);
const FACTORY: Guid = Guid(
    0x770aae78,
    0xf26f,
    0x4dba,
    [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
);
const THREADS: Guid = Guid(
    0x9b7e4e00,
    0x342c,
    0x4106,
    [0xa1, 0x9f, 0x4f, 0x27, 0x04, 0xf6, 0x89, 0xf0],
);
/// Whole slices of H.264, HEVC, VP9 and AV1.
const AVC: Guid = Guid(
    0x1b81be68,
    0xa0c7,
    0x11d3,
    [0xb9, 0x84, 0x00, 0xc0, 0x4f, 0x2e, 0x73, 0xc5],
);
const HEVC: Guid = Guid(
    0x5b11d51b,
    0x2f4c,
    0x4452,
    [0xbc, 0xc3, 0x09, 0xf2, 0xa1, 0x16, 0x0c, 0xc0],
);
const HEVC10: Guid = Guid(
    0x107af0e0,
    0xef1a,
    0x4d19,
    [0xab, 0xa8, 0x67, 0xa1, 0x63, 0x07, 0x3d, 0x13],
);
const VP9: Guid = Guid(
    0x463707f8,
    0xa1d0,
    0x4585,
    [0x87, 0x6d, 0x83, 0xaa, 0x6d, 0x60, 0xb8, 0x9e],
);
const VP9_10: Guid = Guid(
    0xa4c749ef,
    0x6ecf,
    0x48aa,
    [0x84, 0x48, 0x50, 0xa7, 0xa1, 0x16, 0x5f, 0xf7],
);
const AV1: Guid = Guid(
    0xb8be4ccb,
    0xcf53,
    0x46ba,
    [0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a],
);
/// Buffers without encryption.
const OPEN: Guid = Guid(
    0x1b81bed0,
    0xa0c7,
    0x11d3,
    [0xb9, 0x84, 0x00, 0xc0, 0x4f, 0x2e, 0x73, 0xc5],
);
#[repr(C)]
struct Adapter {
    name: [u16; 128],
    ids: [u32; 4],
    memory: [usize; 3],
    luid: [u32; 2],
    flags: u32,
}
#[repr(C)]
struct Want {
    profile: Guid,
    w: u32,
    h: u32,
    format: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Config {
    encryption: [Guid; 3],
    /// How slices are described.
    raw: u32,
    others: [u32; 11],
    fewest: u16,
    special: u16,
}
#[repr(C)]
struct View {
    profile: Guid,
    dimension: u32,
    slice: u32,
}
#[repr(C)]
struct Piece {
    kind: u32,
    index: u32,
    offset: u32,
    size: u32,
    first: u32,
    blocks: u32,
    others: [u32; 4],
    vector: Pointer,
    more: [u32; 5],
}
#[repr(C)]
struct Mapped {
    data: *const u8,
    row: u32,
    depth: u32,
}
const _: () = assert!(size_of::<Config>() == 100 && size_of::<View>() == 24);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Piece>() == 72 && size_of::<Adapter>() == 312);

/// A graphics card. It stays open as long as the program runs.
struct Card {
    name: String,
    device: Object,
    context: Object,
    video: Object,
    decoding: Object,
    /// Calls to the context come one at a time.
    lock: Mutex<()>,
}
// SAFETY: the device takes calls from any thread and the lock guards the
// contexts.
unsafe impl Send for Card {}
unsafe impl Sync for Card {}

fn good(result: i32) -> Option<()> {
    (result >= 0).then_some(())
}
fn object(make: impl FnOnce(*mut Pointer) -> i32) -> Option<Object> {
    let mut out = Object(null_mut());
    good(make(&mut out.0))?;
    (!out.0.is_null()).then_some(out)
}
/// Another interface of an object.
/// # Safety
/// The object must exist.
unsafe fn face(o: &Object, id: &Guid) -> Option<Object> {
    // SAFETY: QueryInterface is number 0 of every interface.
    object(|out| unsafe { call!(o.0, 0, id => *const Guid, out => *mut Pointer) })
}
/// A function of a library of the system.
fn function(library: &str, name: &CStr) -> Option<Pointer> {
    let library: Vec<u16> = library.encode_utf16().chain([0]).collect();
    // SAFETY: the names end with a zero. The library is never unloaded.
    unsafe {
        let module = LoadLibraryExW(library.as_ptr(), null_mut(), 0x800);
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, name.as_ptr());
        (!f.is_null()).then_some(f)
    }
}
fn open() -> Option<Vec<Arc<Card>>> {
    type Factory = unsafe extern "system" fn(*const Guid, *mut Pointer) -> i32;
    let make = function("dxgi.dll", c"CreateDXGIFactory1")?;
    // SAFETY: the documented type of the function.
    let factory = unsafe {
        let make = std::mem::transmute::<Pointer, Factory>(make);
        object(|out| make(&FACTORY, out))?
    };
    let adapters = (0..16).map_while(|i| {
        // SAFETY: method 12 of the factory gives the next adapter.
        object(|out| unsafe { call!(factory.0, 12, i => u32, out => *mut Pointer) })
    });
    Some(
        adapters
            .filter_map(|a| Card::open(&a))
            .map(Arc::new)
            .collect(),
    )
}
mod setup;
impl Card {
    fn knows(&self, profile: &Guid, format: u32) -> bool {
        // SAFETY: as above. The profiles have numbers below their count.
        unsafe {
            let v = self.video.0;
            let known = (0..call!(v, 11; u32)).any(|i| {
                let mut p = OPEN;
                call!(v, 12, i => u32, &mut p => *mut Guid) >= 0 && p == *profile
            });
            let mut fine = 0;
            known
                && call!(v, 13, profile => *const Guid, format => u32, &mut fine => *mut i32) >= 0
                && fine != 0
        }
    }
    fn texture(&self, [w, h]: [u32; 2], count: u32, format: u32, staging: bool) -> Option<Object> {
        // Usage, purpose and access of the processor.
        let [usage, bind, access] = if staging {
            [3, 0, 0x20000]
        } else {
            [0, 0x200, 0]
        };
        let want = [w, h, 1, count, format, 1, 0, usage, bind, access, 0];
        // SAFETY: the structure has 11 numbers.
        object(|out| unsafe {
            call!(self.device.0, 5, want.as_ptr() => *const u32, null() => *const c_void,
                out => *mut Pointer)
        })
    }
}
pub fn devices() -> Vec<Box<dyn Device>> {
    static CARDS: OnceLock<Vec<Arc<Card>>> = OnceLock::new();
    let all = CARDS.get_or_init(|| open().unwrap_or_default());
    all.iter()
        .map(|c| Box::new(One(c.clone())) as Box<dyn Device>)
        .collect()
}
struct One(Arc<Card>);
struct Decoder {
    decoder: Object,
    views: Vec<Object>,
    /// One texture with all pictures.
    pictures: Object,
    size: [u32; 2],
    format: u32,
    /// Macroblocks of a picture, for H.264 only.
    blocks: u32,
    depth: usize,
    /// Textures which the processor can read, for further use.
    copies: Arc<Mutex<Vec<Object>>>,
    shared: shared::Pool,
    card: Arc<Card>,
}
// SAFETY: as for the card, whose lock guards the use of all of them.
unsafe impl Send for Decoder {}
unsafe impl Sync for Decoder {}
/// The card is busy.
const PENDING: i32 = 0x8000000a_u32 as i32;
const DRAWING: i32 = 0x887a000a_u32 as i32;
impl Decoder {
    fn copy_buffer(&self, b: &Buffer) -> Option<()> {
        let (c, d) = (self.card.decoding.0, self.decoder.0);
        let (mut room, mut data) = (0u32, null_mut::<u8>());
        // SAFETY: the memory has `room` bytes until it is given back.
        unsafe {
            good(
                call!(c, 7, d => Pointer, b.kind => u32, &mut room => *mut u32,
                    &mut data => *mut *mut u8),
            )?;
            let fits = !data.is_null() && b.data.len() <= room as usize;
            if fits {
                std::ptr::copy_nonoverlapping(b.data.as_ptr(), data, b.data.len())
            }
            good(call!(c, 8, d => Pointer, b.kind => u32))?;
            if !fits {
                return None;
            }
        }
        Some(())
    }
    /// Hand over the buffers of a picture that was begun.
    fn fill(&self, buffers: &[Buffer]) -> Option<()> {
        let (c, d) = (self.card.decoding.0, self.decoder.0);
        let mut pieces = vec![];
        for b in buffers {
            self.copy_buffer(b)?;
            pieces.push(Piece {
                kind: b.kind,
                index: 0,
                offset: 0,
                size: b.data.len() as u32,
                first: 0,
                // Of the slices and their descriptions.
                blocks: if b.kind > 4 { self.blocks } else { 0 },
                others: [0; 4],
                vector: null_mut(),
                more: [0; 5],
            })
        }
        // SAFETY: as many pieces as are named.
        unsafe {
            good(call!(c, 11, d => Pointer, pieces.len() as u32 => u32,
                pieces.as_ptr() => *const Piece))
        }
    }
}
impl Machine for Decoder {
    fn name(&self, slot: usize) -> u32 {
        slot as u32
    }
    fn submit(&self, slot: usize, buffers: &[Buffer]) -> Option<()> {
        let _guard = self.card.lock.lock().unwrap();
        let (c, d) = (self.card.decoding.0, self.decoder.0);
        let start = Instant::now();
        // SAFETY: documented methods. A picture that was begun is ended.
        unsafe {
            loop {
                let begun = call!(c, 9, d => Pointer, self.views[slot].0 => Pointer, 0 => u32,
                    null() => *const c_void);
                let busy = matches!(begun, PENDING | DRAWING);
                if !busy || start.elapsed() > Duration::from_millis(500) {
                    good(begun)?;
                    break;
                }
                std::thread::sleep(Duration::from_millis(1))
            }
            let filled = self.fill(buffers);
            good(call!(c, 10, d => Pointer))?;
            filled
        }
    }
    fn export(&self, slot: usize, size: (usize, usize)) -> Option<DmaBuffers> {
        self.share(slot, size)
    }
    fn read(&self, slot: usize) -> Option<Reading> {
        self.readback(slot)
    }
}
mod readback;
