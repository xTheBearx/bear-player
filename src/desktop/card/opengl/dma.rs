//! Borrow VA-API DMA-BUF planes as ordinary OpenGL textures through EGL.
use super::{Device, Functions, TEXTURE_2D, TEXTURE0, extension};
use bear_player::DmaPlane;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::os::fd::AsRawFd;
use std::ptr::null_mut;

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;
type Current = unsafe extern "C" fn() -> Handle;
type Resolve = unsafe extern "C" fn(*const c_char) -> Handle;
type Query = unsafe extern "C" fn(Handle, i32) -> *const c_char;
type Create = unsafe extern "C" fn(
    display: Handle,
    context: Handle,
    target: c_uint,
    buffer: Handle,
    attributes: *const c_int,
) -> Handle;
type Destroy = unsafe extern "C" fn(Handle, Handle) -> u32;
type Target = unsafe extern "C" fn(u32, Handle);
type Modifiers = unsafe extern "C" fn(
    display: Handle,
    format: c_int,
    capacity: c_int,
    values: *mut u64,
    external_only: *mut c_uint,
    count: *mut c_int,
) -> c_uint;

const R8: u32 = u32::from_le_bytes(*b"R8  ");
const GR88: u32 = u32::from_le_bytes(*b"GR88");
const IMPLICIT: u64 = (1 << 56) - 1; // DRM_FORMAT_MOD_INVALID
const LINUX_DMA_BUF: u32 = 0x3270;
const NONE: i32 = 0x3038;
const EXTENSIONS: i32 = 0x3055;
type Planes = [DmaPlane; 2];

fn validate([y, uv]: &Planes) -> Result<()> {
    let dimensions = (y.width.div_ceil(2), y.height.div_ceil(2));
    let format = (y.format, uv.format);
    if format != (R8, GR88) || (uv.width, uv.height) != dimensions {
        return Err("Expected NV12 luma and interleaved chroma".into());
    }
    for (p, channels) in [(y, 1), (uv, 2)] {
        if p.width == 0
            || p.height == 0
            || p.pitch < p.width.saturating_mul(channels)
            || [p.width, p.height, p.pitch, p.offset]
                .iter()
                .any(|&v| v > i32::MAX as u32)
        {
            return Err("Invalid DMA-BUF plane layout".into());
        }
    }
    Ok(())
}

fn attributes(p: &DmaPlane, modifiers: bool) -> Result<[i32; 17]> {
    let mut out = [
        0x3057,
        p.width as i32,
        0x3056,
        p.height as i32,
        0x3271,
        p.format as i32,
        0x3272,
        p.file.as_raw_fd(),
        0x3273,
        p.offset as i32,
        0x3274,
        p.pitch as i32,
        NONE,
        0,
        0,
        0,
        NONE,
    ];
    if p.modifier == IMPLICIT || (!modifiers && p.modifier != 0) {
        return Err("Unsupported DMA-BUF modifier".into());
    }
    if modifiers {
        let (lo, hi) = (p.modifier as i32, (p.modifier >> 32) as i32);
        out[12..16].copy_from_slice(&[0x3443, lo, 0x3444, hi]);
    }
    Ok(out)
}

struct Library(Handle);

impl Library {
    fn open() -> Result<Self> {
        let mode = libc::RTLD_NOLOAD | libc::RTLD_LAZY;
        // SAFETY: take a reference only if EGL is already loaded.
        let handle = unsafe { libc::dlopen(c"libEGL.so.1".as_ptr(), mode) };
        address(handle).map(Self)
    }

    fn symbol(&self, name: &CStr) -> Result<Handle> {
        // SAFETY: the loader handle is retained until the importer drops.
        address(unsafe { libc::dlsym(self.0, name.as_ptr()) })
    }
}

fn address(pointer: Handle) -> Result<Handle> {
    if pointer.is_null() {
        Err("EGL image import unavailable".into())
    } else {
        Ok(pointer)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: release the reference from open() exactly once.
        unsafe { libc::dlclose(self.0) };
    }
}

struct Context {
    display: Current,
    context: Current,
    expected: (Handle, Handle),
}

impl Context {
    fn current(lib: &Library) -> Result<Self> {
        // SAFETY: EGL exposes both as functions taking no arguments.
        unsafe {
            let a = lib.symbol(c"eglGetCurrentDisplay")?;
            let b = lib.symbol(c"eglGetCurrentContext")?;
            let display: Current = std::mem::transmute(a);
            let context: Current = std::mem::transmute(b);
            let expected = (address(display())?, address(context())?);
            Ok(Self {
                display,
                context,
                expected,
            })
        }
    }

    fn check(&self) -> Result<Handle> {
        // SAFETY: both entry points are retained by Importer.
        let current = unsafe { ((self.display)(), (self.context)()) };
        if current != self.expected {
            return Err("EGL context changed".into());
        }
        Ok(current.0)
    }
}

fn extensions(lib: &Library, display: Handle) -> Result<bool> {
    // SAFETY: query the current display while EGL owns the returned string.
    let text = unsafe {
        let query: Query = std::mem::transmute(lib.symbol(c"eglQueryString")?);
        let s = query(display, EXTENSIONS);
        if s.is_null() {
            return Err("Cannot read EGL extensions".into());
        }
        CStr::from_ptr(s)
    };
    support(text.to_bytes(), extension(c"GL_OES_EGL_image"))
}

fn support(text: &[u8], gl: bool) -> Result<bool> {
    let has = |name: &[u8]| text.split(|&b| b == b' ').any(|v| v == name);
    if !gl
        || !has(b"EGL_EXT_image_dma_buf_import")
        || !(has(b"EGL_KHR_image_base") || has(b"EGL_KHR_image"))
    {
        return Err("DMA-BUF import requires EGL and GL image support".into());
    }
    Ok(has(b"EGL_EXT_image_dma_buf_import_modifiers"))
}

pub(super) struct Importer {
    _lib: Library,
    ctx: Context,
    create: Create,
    image: Binding,
    modifiers: Option<Modifiers>,
    checked: [Option<u64>; 2],
}

impl Importer {
    fn new() -> Result<Self> {
        let lib = Library::open()?;
        let ctx = Context::current(&lib)?;
        let explicit = extensions(&lib, ctx.check()?)?;
        // SAFETY: each extension was checked and uses its EGL or GL ABI.
        unsafe {
            let entry = lib.symbol(c"eglGetProcAddress")?;
            let resolve: Resolve = std::mem::transmute(entry);
            let get = |s: &CStr| address(resolve(s.as_ptr()));
            let modifiers = if explicit {
                let query = get(c"eglQueryDmaBufModifiersEXT")?;
                Some(std::mem::transmute::<Handle, Modifiers>(query))
            } else {
                None
            };
            let create = get(c"eglCreateImageKHR")?;
            Ok(Self {
                _lib: lib,
                ctx,
                modifiers,
                create: std::mem::transmute::<Handle, Create>(create),
                image: Binding::load(get)?,
                checked: [None; 2],
            })
        }
    }

    fn check_layout(&mut self, p: &DmaPlane, i: usize) -> Result<()> {
        let Some(query) = self.modifiers else {
            return Ok(());
        };
        if self.checked[i] == Some(p.modifier) {
            return Ok(());
        }
        if !self.supported(p, query)? {
            return Err("DMA-BUF layout cannot be sampled as 2D".into());
        }
        self.checked[i] = Some(p.modifier);
        Ok(())
    }

    fn supported(&self, p: &DmaPlane, query: Modifiers) -> Result<bool> {
        let mut ids = [0u64; 256];
        let mut external = [0u32; 256];
        let mut count = 0;
        // SAFETY: both arrays have room for the requested 256 entries.
        let ok = unsafe {
            query(
                self.ctx.check()?,
                p.format as i32,
                ids.len() as i32,
                ids.as_mut_ptr(),
                external.as_mut_ptr(),
                &mut count,
            )
        };
        let sampled = ids
            .iter()
            .zip(external)
            .take(count.max(0) as usize)
            .any(|(&id, only)| id == p.modifier && only == 0);
        Ok(ok != 0 && sampled)
    }

    fn bind(&self, gl: &Functions, p: &DmaPlane, id: u32) -> Result<()> {
        let display = self.ctx.check()?;
        let list = attributes(p, self.modifiers.is_some())?;
        // SAFETY: the caller owns this texture on the current context.
        unsafe {
            (gl.bind_texture)(TEXTURE_2D, id);
            gl.parameters();
            if (gl.error)() != 0 {
                return Err("Cannot configure DMA-BUF texture".into());
            }
            // EGL borrows the live descriptor and terminated attributes.
            let image = (self.create)(
                display,
                null_mut(),
                LINUX_DMA_BUF,
                null_mut(),
                list.as_ptr(),
            );
            self.image.attach(display, image, gl.error)
        }
    }

    fn available(slot: &mut Option<Self>) -> Result<&mut Self> {
        if slot.is_none() {
            *slot = Some(Self::new()?);
        }
        Ok(slot.as_mut().unwrap())
    }

    fn ready(&mut self, planes: &Planes) -> Result<()> {
        self.ctx.check()?;
        for (i, plane) in planes.iter().enumerate() {
            self.check_layout(plane, i)?;
        }
        Ok(())
    }
}

struct Binding {
    destroy: Destroy,
    target: Target,
}

impl Binding {
    unsafe fn load(get: impl Fn(&CStr) -> Result<Handle>) -> Result<Self> {
        let destroy = get(c"eglDestroyImageKHR")?;
        let target = get(c"glEGLImageTargetTexture2DOES")?;
        // SAFETY: the caller resolves the checked EGL and GL extensions.
        unsafe {
            Ok(Self {
                destroy: std::mem::transmute::<Handle, Destroy>(destroy),
                target: std::mem::transmute::<Handle, Target>(target),
            })
        }
    }

    unsafe fn attach(
        &self,
        display: Handle,
        image: Handle,
        error: unsafe extern "C" fn() -> u32,
    ) -> Result<()> {
        // SAFETY: the caller supplies the current context's EGL image.
        // The texture retains storage after EGL releases the image.
        unsafe {
            if image.is_null() {
                return Err("EGL rejected DMA-BUF plane".into());
            }
            (self.target)(TEXTURE_2D, image);
            let released = (self.destroy)(display, image);
            if error() != 0 || released == 0 {
                return Err("Cannot bind EGL image as a texture".into());
            }
        }
        Ok(())
    }
}

impl Device {
    pub fn import(&mut self, planes: &Planes) -> Result<()> {
        validate(planes)?;
        let dma = Importer::available(&mut self.dma)?;
        dma.ready(planes)?;
        let mut names = [0; 2];
        let gl = &self.f;
        // SAFETY: submit a complete pair or discard temporary textures.
        // Restore the renderer's bindings on either path.
        unsafe {
            gl.clear_errors()?;
            (gl.push)(0x40000);
            if (gl.error)() != 0 {
                return Err("Cannot save OpenGL state".into());
            }
            (gl.active_texture)(TEXTURE0);
            (gl.gen_textures)(2, names.as_mut_ptr());
            let result = planes
                .iter()
                .zip(names)
                .try_for_each(|(p, name)| dma.bind(gl, p, name));
            (gl.pop)();
            if result.is_ok() {
                self.textures[..2].swap_with_slice(&mut names);
                self.count = 2;
            }
            (gl.delete_textures)(2, names.as_ptr());
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    fn plane(format: u32, width: u32, height: u32) -> DmaPlane {
        DmaPlane {
            file: File::open("/dev/null").unwrap().into(),
            format,
            width,
            height,
            pitch: 16,
            offset: 32,
            modifier: 0,
        }
    }

    #[test]
    fn layout_checks_formats_unsigned_values_and_odd_sizes() {
        let mut planes = [plane(R8, 9, 7), plane(GR88, 5, 4)];
        validate(&planes).unwrap();
        planes[1].width = 4;
        assert!(validate(&planes).is_err());
        planes[1].width = 5;
        planes[1].pitch = 9;
        assert!(validate(&planes).is_err());
        planes[1].pitch = 10;
        planes[0].offset = u32::MAX;
        assert!(validate(&planes).is_err());
        planes[0].offset = 0;
        planes[1].format = R8;
        assert!(validate(&planes).is_err());
    }

    #[test]
    fn modifiers_preserve_bits_or_require_linear_memory() {
        let mut p = plane(GR88, 5, 4);
        let linear = attributes(&p, false).unwrap();
        assert_eq!(linear[7], p.file.as_raw_fd());
        assert_eq!(linear[9], 32);
        assert_eq!(linear[11], 16);
        assert_eq!(linear[12], NONE);
        p.modifier = 0xf012_3456_89ab_cdef;
        assert!(attributes(&p, false).is_err());
        let full = attributes(&p, true).unwrap();
        assert_eq!(full[12], 0x3443);
        assert_eq!(full[13] as u32, 0x89ab_cdef);
        assert_eq!(full[14], 0x3444);
        assert_eq!(full[15] as u32, 0xf012_3456);
        assert_eq!(full[16], NONE);
        p.modifier = IMPLICIT;
        assert!(attributes(&p, true).is_err());
    }

    #[test]
    fn exact_extensions_and_both_apis_are_required() {
        let basic = b"EGL_KHR_image_base EGL_EXT_image_dma_buf_import";
        let extra = b"EGL_KHR_image EGL_EXT_image_dma_buf_import_modifiers";
        assert!(support(extra, true).is_err());
        assert!(support(b"EGL_EXT_image_dma_buf_import", true).is_err());
        assert!(support(basic, false).is_err());
        assert!(!support(basic, true).unwrap());
        let all = [&basic[..], b" ", extra].concat();
        assert!(support(&all, true).unwrap());
    }

    #[test]
    fn lost_display_or_context_stops_import() {
        extern "C" fn none() -> Handle {
            null_mut()
        }
        extern "C" fn handle() -> Handle {
            std::ptr::dangling_mut::<u8>().cast()
        }
        let mut ctx = Context {
            display: handle,
            context: handle,
            expected: (handle(), handle()),
        };
        assert_eq!(ctx.check().unwrap(), handle());
        ctx.context = none;
        assert!(ctx.check().is_err());
        ctx.context = handle;
        ctx.display = none;
        assert!(ctx.check().is_err());
    }

    static RELEASED: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn destroy(_: Handle, _: Handle) -> u32 {
        RELEASED.fetch_add(1, Relaxed);
        1
    }

    #[test]
    fn target_error_releases_image_once_and_null_skips_destruction() {
        extern "C" fn target(_: u32, _: Handle) {}
        extern "C" fn error() -> u32 {
            0x502
        }
        let images = Binding { destroy, target };
        let display = std::ptr::dangling_mut::<u8>().cast();
        // SAFETY: these functions never dereference the dummy handles.
        unsafe {
            assert!(images.attach(display, display, error).is_err());
            assert!(images.attach(display, null_mut(), error).is_err());
        }
        assert_eq!(RELEASED.load(Relaxed), 1);
    }
}
