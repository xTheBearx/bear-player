//! The Video Acceleration API of Linux. Its library is loaded when it is
//! needed, so that the program also runs where there is none.
use super::{Buffer, Device, Format, Machine, Reading, Shape, Sheet};
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "linux")]
mod export;
#[cfg(target_os = "linux")]
use export::Planes;

type Pointer = *mut c_void;
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Pointer;
    fn dlsym(library: Pointer, name: *const c_char) -> Pointer;
}
/// Layout of the samples of a picture in memory.
#[repr(C)]
#[derive(Clone, Copy)]
struct Kind {
    code: u32,
    order: u32,
    bits: u32,
    depth: u32,
    masks: [u32; 4],
    reserved: [u32; 4],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Image {
    id: u32,
    kind: Kind,
    buffer: u32,
    w: u16,
    h: u16,
    size: u32,
    planes: u32,
    pitches: [u32; 3],
    offsets: [u32; 3],
    palette: [i32; 2],
    parts: [u8; 4],
    reserved: [u32; 4],
}
#[repr(C)]
struct Attribute {
    kind: c_int,
    value: u32,
}
#[repr(C)]
struct Wish {
    kind: c_int,
    flags: u32,
    /// The kind of the value: a number.
    number: c_int,
    value: u64,
}
const _: () = assert!(size_of::<Image>() == 120 && size_of::<Wish>() == 24);
macro_rules! functions {
    ($($name:ident = $symbol:literal ($($type:ty),*);)*) => {
        /// The library. All of these return zero for success.
        struct Library {
            #[cfg(target_os = "linux")]
            export: Option<export::Export>,
            $($name: unsafe extern "C" fn(Pointer $(, $type)*) -> c_int,)*
        }
        impl Library {
            /// # Safety
            /// The handle must be that of the library.
            unsafe fn load(library: Pointer) -> Option<Self> {
                // SAFETY: the types are those of va.h.
                unsafe {
                    $(let $name = dlsym(library, $symbol.as_ptr());
                    if $name.is_null() {
                        return None;
                    })*
                    Some(Self {
                        #[cfg(target_os = "linux")]
                        export: export::load(library),
                        $($name: std::mem::transmute::<
                            Pointer,
                            unsafe extern "C" fn(Pointer $(, $type)*) -> c_int,
                        >($name),)*
                    })
                }
            }
        }
    };
}
functions! {
    initialize = c"vaInitialize" (*mut c_int, *mut c_int);
    most_entries = c"vaMaxNumEntrypoints" ();
    entries = c"vaQueryConfigEntrypoints" (c_int, *mut c_int, *mut c_int);
    attributes = c"vaGetConfigAttributes" (c_int, c_int, *mut Attribute, c_int);
    create_config = c"vaCreateConfig" (c_int, c_int, *mut Attribute, c_int, *mut u32);
    destroy_config = c"vaDestroyConfig" (u32);
    create_surfaces = c"vaCreateSurfaces"
        (c_uint, c_uint, c_uint, *mut u32, c_uint, *mut Wish, c_uint);
    destroy_surfaces = c"vaDestroySurfaces" (*mut u32, c_int);
    create_context = c"vaCreateContext"
        (u32, c_int, c_int, c_int, *mut u32, c_int, *mut u32);
    destroy_context = c"vaDestroyContext" (u32);
    create_buffer = c"vaCreateBuffer"
        (u32, c_int, c_uint, c_uint, *const c_void, *mut u32);
    destroy_buffer = c"vaDestroyBuffer" (u32);
    begin = c"vaBeginPicture" (u32, u32);
    render = c"vaRenderPicture" (u32, *mut u32, c_int);
    end = c"vaEndPicture" (u32);
    sync = c"vaSyncSurface" (u32);
    create_image = c"vaCreateImage" (*const Kind, c_int, c_int, *mut Image);
    derive_image = c"vaDeriveImage" (u32, *mut Image);
    destroy_image = c"vaDestroyImage" (u32);
    get_image = c"vaGetImage" (u32, c_int, c_int, c_uint, c_uint, u32);
    map = c"vaMapBuffer" (u32, *mut Pointer);
    unmap = c"vaUnmapBuffer" (u32);
}
/// A driver for a card. It stays open as long as the program runs.
struct Display {
    library: Library,
    display: Pointer,
    name: String,
    /// Not every driver likes to be called by several threads.
    lock: Mutex<()>,
    _file: File,
}
// SAFETY: the library takes calls from any thread.
unsafe impl Send for Display {}
unsafe impl Sync for Display {}
impl Display {
    fn open(path: &str) -> Option<Self> {
        let file = File::options().read(true).write(true).open(path).ok()?;
        // SAFETY: documented functions of the library, which is never
        // unloaded. The file stays open.
        unsafe {
            const NOW_AND_GLOBAL: c_int = 0x102;
            let main = dlopen(c"libva.so.2".as_ptr(), NOW_AND_GLOBAL);
            let drm = dlopen(c"libva-drm.so.2".as_ptr(), NOW_AND_GLOBAL);
            if main.is_null() || drm.is_null() {
                return None;
            }
            let library = Library::load(main)?;
            let get = dlsym(drm, c"vaGetDisplayDRM".as_ptr());
            if get.is_null() {
                return None;
            }
            let get = std::mem::transmute::<Pointer, unsafe extern "C" fn(c_int) -> Pointer>(get);
            let display = get(file.as_raw_fd());
            if display.is_null() {
                return None;
            }
            // Messages would end up between those of the program.
            type Quiet = unsafe extern "C" fn(Pointer, Pointer, Pointer) -> Pointer;
            for name in [c"vaSetInfoCallback", c"vaSetErrorCallback"] {
                let f = dlsym(main, name.as_ptr());
                if !f.is_null() {
                    std::mem::transmute::<Pointer, Quiet>(f)(display, null_mut(), null_mut());
                }
            }
            let mut version = [0; 2];
            let [a, b] = &mut version;
            if (library.initialize)(display, a, b) != 0 {
                return None;
            }
            let vendor = dlsym(main, c"vaQueryVendorString".as_ptr());
            let mut name = String::from("VA-API");
            if !vendor.is_null() {
                type Vendor = unsafe extern "C" fn(Pointer) -> *const c_char;
                let text = std::mem::transmute::<Pointer, Vendor>(vendor)(display);
                if !text.is_null() {
                    name += ": ";
                    name += &CStr::from_ptr(text).to_string_lossy()
                }
            }
            Some(Self {
                library,
                display,
                name,
                lock: Mutex::new(()),
                _file: file,
            })
        }
    }
}
struct Card(Arc<Display>);
pub fn devices() -> Vec<Box<dyn Device>> {
    static DISPLAYS: OnceLock<Vec<Arc<Display>>> = OnceLock::new();
    let all = DISPLAYS.get_or_init(|| {
        (128..136)
            .filter_map(|n| Display::open(&format!("/dev/dri/renderD{n}")))
            .map(Arc::new)
            .collect()
    });
    all.iter()
        .map(|d| Box::new(Card(d.clone())) as Box<dyn Device>)
        .collect()
}
impl Device for Card {
    fn name(&self) -> String {
        self.0.name.clone()
    }
    fn make(&self, shape: &Shape, count: usize) -> Option<Box<dyn Machine>> {
        let wide = shape.depth > 8;
        // The wider profiles of H.264 include the others.
        let profiles: &[c_int] = match (shape.format, wide) {
            (Format::Avc, false) => &[7, 6, 13],
            (Format::Hevc, false) => &[17],
            (Format::Hevc, true) => &[18],
            (Format::Vp9, false) => &[19],
            (Format::Vp9, true) => &[21],
            (Format::Av1, _) => &[32],
            _ => return None,
        };
        let d = &self.0;
        let _guard = d.lock.lock().unwrap();
        let profile = profiles.iter().find(|&&p| d.decodes(p, shape))?;
        // What was made is destroyed when it is dropped.
        let mut made = Decoder {
            display: self.0.clone(),
            config: None,
            context: None,
            surfaces: vec![],
            wide,
            depth: shape.depth,
            size: (shape.w, shape.h),
        };
        let done = made.set_up(*profile, count);
        drop(_guard);
        done.map(|_| Box::new(made) as Box<dyn Machine>)
    }
}
/// Decoding from whole slices.
const DECODE: c_int = 1;
impl Display {
    fn decodes(&self, profile: c_int, shape: &Shape) -> bool {
        // SAFETY: the lists have the room the library asks for.
        unsafe {
            let l = &self.library;
            let most = (l.most_entries)(self.display).clamp(1, 1000) as usize;
            let mut list = vec![0; most];
            let mut count = 0;
            let done = (l.entries)(self.display, profile, list.as_mut_ptr(), &mut count);
            if done != 0 || !list[..most.min(count.max(0) as usize)].contains(&DECODE) {
                return false;
            }
            // Layouts, and the largest width and height.
            let mut wants = [0, 18, 19].map(|kind| Attribute { kind, value: 0 });
            let n = wants.len() as c_int;
            if (l.attributes)(self.display, profile, DECODE, wants.as_mut_ptr(), n) != 0 {
                return false;
            }
            let [layouts, w, h] = wants.map(|a| a.value);
            let fits = |limit: u32, n: usize| {
                limit == u32::MAX >> 1 || limit >> 31 != 0 || limit as usize >= n
            };
            layouts & layout(shape.depth > 8) != 0 && fits(w, shape.w) && fits(h, shape.h)
        }
    }
}
/// Chroma at half the size, with 8 or 10 bits.
fn layout(wide: bool) -> u32 {
    if wide { 0x100 } else { 1 }
}
fn code(wide: bool) -> u32 {
    u32::from_le_bytes(if wide { *b"P010" } else { *b"NV12" })
}
struct Decoder {
    display: Arc<Display>,
    config: Option<u32>,
    context: Option<u32>,
    surfaces: Vec<u32>,
    wide: bool,
    depth: usize,
    size: (usize, usize),
}
impl Decoder {
    fn set_up(&mut self, profile: c_int, count: usize) -> Option<()> {
        let (l, d) = (&self.display.library, self.display.display);
        let (w, h) = (self.size.0 as c_uint, self.size.1 as c_uint);
        // SAFETY: the pointers lead to as many values as are named.
        unsafe {
            let mut id = 0;
            let mut want = Attribute {
                kind: 0,
                value: layout(self.wide),
            };
            if (l.create_config)(d, profile, DECODE, &mut want, 1, &mut id) != 0 {
                return None;
            }
            self.config = Some(id);
            let mut list = vec![0; count];
            let n = count as c_uint;
            // The layout in memory, which can be set.
            let mut wish = Wish {
                kind: 1,
                flags: 2,
                number: 1,
                value: code(self.wide) as u64,
            };
            let layout = layout(self.wide);
            let mut done = (l.create_surfaces)(d, layout, w, h, list.as_mut_ptr(), n, &mut wish, 1);
            if done != 0 {
                done = (l.create_surfaces)(d, layout, w, h, list.as_mut_ptr(), n, null_mut(), 0)
            }
            if done != 0 {
                return None;
            }
            self.surfaces = list.clone();
            // The pictures are whole frames in memory.
            const PROGRESSIVE: c_int = 1;
            let (w, h, n) = (w as c_int, h as c_int, count as c_int);
            let list = list.as_mut_ptr();
            if (l.create_context)(d, self.config?, w, h, PROGRESSIVE, list, n, &mut id) != 0 {
                return None;
            }
            self.context = Some(id)
        }
        Some(())
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        let _guard = self.display.lock.lock().unwrap();
        let (l, d) = (&self.display.library, self.display.display);
        // SAFETY: these were made in `set_up` and are not used any more.
        unsafe {
            if let Some(c) = self.context {
                (l.destroy_context)(d, c);
            }
            if !self.surfaces.is_empty() {
                let n = self.surfaces.len() as c_int;
                (l.destroy_surfaces)(d, self.surfaces.as_mut_ptr(), n);
            }
            if let Some(c) = self.config {
                (l.destroy_config)(d, c);
            }
        }
    }
}
impl Machine for Decoder {
    #[cfg(target_os = "linux")]
    fn export(&self, slot: usize, size: (usize, usize)) -> Option<Planes> {
        export::surface(self, slot, size)
    }
    fn name(&self, slot: usize) -> u32 {
        self.surfaces[slot]
    }
    fn submit(&self, slot: usize, buffers: &[Buffer]) -> Option<()> {
        let _guard = self.display.lock.lock().unwrap();
        let (l, d) = (&self.display.library, self.display.display);
        let context = self.context?;
        let mut made = vec![];
        // SAFETY: the library copies the data of the buffers. Each element
        // has the size of its structure.
        unsafe {
            let mut fine = true;
            for b in buffers {
                let size = (b.data.len() / b.count.max(1)) as c_uint;
                let (kind, count) = (b.kind as c_int, b.count as c_uint);
                let data = b.data.as_ptr().cast();
                let mut id = 0;
                fine = (l.create_buffer)(d, context, kind, size, count, data, &mut id) == 0;
                if !fine {
                    break;
                }
                made.push(id)
            }
            if fine {
                fine = (l.begin)(d, context, self.surfaces[slot]) == 0;
                if fine {
                    // The description of the picture comes first.
                    let n = buffers.iter().take_while(|b| b.kind < 4).count();
                    for part in [0..n, n..made.len()] {
                        let part = &mut made[part];
                        if !part.is_empty() {
                            let n = part.len() as c_int;
                            fine &= (l.render)(d, context, part.as_mut_ptr(), n) == 0
                        }
                    }
                    fine &= (l.end)(d, context) == 0
                }
            }
            for id in made {
                (l.destroy_buffer)(d, id);
            }
            fine.then_some(())
        }
    }
    fn read(&self, slot: usize) -> Option<Reading> {
        let display = self.display.clone();
        let (surface, wide, depth) = (self.surfaces[slot], self.wide, self.depth);
        let (w, h) = self.size;
        Some(Box::new(move || {
            let (l, d) = (&display.library, display.display);
            // SAFETY: the surface lives at least as long as the caller, who
            // keeps the decoder. An image is destroyed after its use.
            unsafe {
                // This also tells when decoding failed.
                if (l.sync)(d, surface) != 0 {
                    return None;
                }
                let guard = display.lock.lock().unwrap();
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
                let mut data = null_mut();
                let mapped = (l.map)(d, image.buffer, &mut data) == 0;
                drop(guard);
                let sheet = mapped.then(|| sheet(&image, data.cast(), wide, depth, h));
                let _guard = display.lock.lock().unwrap();
                if mapped {
                    (l.unmap)(d, image.buffer);
                }
                (l.destroy_image)(d, image.id);
                sheet?
            }
        }))
    }
}
/// Copy an image.
/// # Safety
/// `data` must be the memory of the image.
unsafe fn sheet(m: &Image, data: *const u8, wide: bool, depth: usize, h: usize) -> Option<Sheet> {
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
