//! Export synchronized, read-only VA-API NV12 surfaces as DRM PRIME 2.

use super::{Decoder, Pointer as Ptr, c_int, dlsym};
use crate::hardware::direct::DmaPlane;
use std::os::fd::{FromRawFd, OwnedFd};

pub(super) type Planes = [DmaPlane; 2];
pub(super) type Export = unsafe extern "C" fn(Ptr, u32, u32, u32, Ptr) -> i32;

// va_drmcommon.h, va.h and drm_fourcc.h.
const PRIME_2: u32 = 0x4000_0000;
const READ_ONLY: u32 = 1;
const SEPARATE_LAYERS: u32 = 4;
const R8: u32 = u32::from_le_bytes(*b"R8  ");
const GR88: u32 = u32::from_le_bytes(*b"GR88");
const INVALID_MODIFIER: u64 = (1 << 56) - 1;

/// # Safety
/// The handle must be for libva and remain open for all decoder calls.
pub(super) unsafe fn load(library: Ptr) -> Option<Export> {
    // SAFETY: use the va.h signature only if this optional symbol exists.
    let p = unsafe { dlsym(library, c"vaExportSurfaceHandle".as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller retains the library containing this function.
    Some(unsafe { std::mem::transmute::<Ptr, Export>(p) })
}

#[repr(C)]
struct Object {
    fd: c_int,
    size: u32,
    modifier: u64,
}

impl Default for Object {
    fn default() -> Self {
        Self {
            fd: -1,
            size: 0,
            modifier: INVALID_MODIFIER,
        }
    }
}

#[derive(Default)]
#[repr(C)]
struct Layer {
    format: u32,
    planes: u32,
    index: [u32; 4],
    offset: [u32; 4],
    pitch: [u32; 4],
}

/// VADRMPRIMESurfaceDescriptor. Use the driver's object and layer counts
/// only after bounding them by the corresponding fixed-size arrays.
#[derive(Default)]
#[repr(C)]
struct Descriptor {
    fourcc: u32,
    width: u32,
    height: u32,
    count: u32,
    objects: [Object; 4],
    layers: u32,
    layout: [Layer; 4],
}

const _: () = {
    assert!(size_of::<Object>() == 16 && size_of::<Layer>() == 56);
    assert!(std::mem::offset_of!(Descriptor, objects) == 16);
    assert!(std::mem::offset_of!(Descriptor, layout) == 84);
};

type Size = (usize, usize);

pub(super) fn surface(d: &Decoder, slot: usize, size: Size) -> Option<Planes> {
    if d.depth != 8 || size.0 > d.size.0 || size.1 > d.size.1 {
        return None;
    }
    let screen = &d.display;
    let export = screen.library.export?;
    let surface = *d.surfaces.get(slot)?;
    let display = screen.display;
    // SAFETY: the worker holds the live surface during synchronization,
    // just as in the normal VA image readback path.
    if unsafe { (screen.library.sync)(display, surface) } != 0 {
        return None;
    }
    let _guard = screen.lock.lock().ok()?;
    let mut raw = Descriptor::default();
    let address = std::ptr::from_mut(&mut raw).cast();
    let flags = READ_ONLY | SEPARATE_LAYERS;
    // SAFETY: PRIME_2 supplies a writable VADRMPRIMESurfaceDescriptor.
    // A failed export transfers no handles. The driver may have already
    // reclaimed partially written integers, so never adopt them on error.
    if unsafe { export(display, surface, PRIME_2, flags, address) } != 0 {
        return None;
    }
    // SAFETY: a successful export transfers the object handles to us.
    unsafe { raw.into_planes(size) }
}

type Files = [Option<OwnedFd>; 4];

impl Descriptor {
    /// # Safety
    /// Each distinct nonnegative fd in a declared object must be a new
    /// handle owned by the caller, even if any other field is invalid.
    /// Adopt every distinct descriptor before checking the image format,
    /// so fallback, including partial validation failure, releases them.
    unsafe fn into_planes(self, size: Size) -> Option<Planes> {
        let mut files: Files = Default::default();
        let count = self.count as usize;
        for (i, obj) in self.objects.iter().take(count).enumerate() {
            let duplicate = self.objects[..i].iter().any(|o| o.fd == obj.fd);
            if obj.fd >= 0 && !duplicate {
                // SAFETY: each returned fd is adopted once and only once.
                files[i] = Some(unsafe { OwnedFd::from_raw_fd(obj.fd) });
            }
        }
        let valid_count = (1..=2).contains(&count);
        if !valid_count || files[..count].iter().any(Option::is_none) {
            return None;
        }
        self.nv12(size, files)
    }

    fn nv12(&self, (w, h): Size, mut files: Files) -> Option<Planes> {
        if self.fourcc != super::code(false) || self.layers != 2 {
            return None;
        }
        let within = |n, limit| (1..=limit as usize).contains(&n);
        if !within(w, self.width) || !within(h, self.height) {
            return None;
        }
        let y = self.plane(0, R8, (w, h))?;
        let uv = self.plane(1, GR88, (w.div_ceil(2), h.div_ceil(2)))?;
        let y_file = files[y.index].take()?;
        let uv_file = if y.index == uv.index {
            if y.end > u64::from(uv.offset) {
                return None;
            }
            y_file.try_clone().ok()?
        } else {
            files[uv.index].take()?
        };
        Some([y.attach(y_file), uv.attach(uv_file)])
    }

    fn plane(&self, i: usize, format: u32, (w, h): Size) -> Option<Plane> {
        let layer = &self.layout[i];
        if layer.format != format || layer.planes != 1 {
            return None;
        }
        let index = layer.index[0] as usize;
        let obj = self.objects.get(index)?;
        let pitch = layer.pitch[0];
        let offset = layer.offset[0];
        let modifier = obj.modifier;
        if index >= self.count as usize || modifier == INVALID_MODIFIER {
            return None;
        }
        let width = u32::try_from(w).ok()?;
        let height = u32::try_from(h).ok()?;
        let row = width.checked_mul(if format == GR88 { 2 } else { 1 })?;
        let end = extent(offset, pitch, row, height)?;
        (end <= u64::from(obj.size)).then_some(Plane {
            index,
            format,
            width,
            height,
            pitch,
            offset,
            modifier,
            end,
        })
    }
}

fn extent(offset: u32, pitch: u32, row: u32, height: u32) -> Option<u64> {
    // EGL receives signed integer attributes. A last row need not include
    // trailing padding. Arithmetic stays in u64 even for a bad descriptor.
    let max = i32::MAX as u32;
    if pitch < row || pitch.max(offset).max(height) > max {
        return None;
    }
    let tail = u64::from(height.checked_sub(1)?) * u64::from(pitch);
    Some(u64::from(offset) + tail + u64::from(row))
}

struct Plane {
    index: usize,
    format: u32,
    width: u32,
    height: u32,
    pitch: u32,
    offset: u32,
    modifier: u64,
    end: u64,
}

impl Plane {
    fn attach(self, file: OwnedFd) -> DmaPlane {
        DmaPlane {
            file,
            width: self.width,
            height: self.height,
            format: self.format,
            offset: self.offset,
            pitch: self.pitch,
            modifier: self.modifier,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{ErrorKind, Read};
    use std::os::fd::{AsRawFd, IntoRawFd};
    use std::os::unix::net::UnixStream;

    // A nonblocking peer sees EOF exactly when the last copy of an
    // exported file is closed, even if another test reuses the fd number.
    fn object(size: u32) -> (Object, UnixStream) {
        let (file, peer) = UnixStream::pair().unwrap();
        peer.set_nonblocking(true).unwrap();
        let obj = Object {
            fd: file.into_raw_fd(),
            size,
            modifier: 0,
        };
        (obj, peer)
    }

    fn image() -> (Descriptor, UnixStream) {
        let (file, peer) = object(38);
        let mut raw = Descriptor {
            fourcc: u32::from_le_bytes(*b"NV12"),
            width: 6,
            height: 4,
            layers: 2,
            count: 1,
            ..Descriptor::default()
        };
        raw.objects[0] = file;
        for (layer, format) in raw.layout.iter_mut().zip([R8, GR88]) {
            layer.format = format;
            layer.planes = 1;
            layer.pitch[0] = 8;
        }
        raw.layout[1].offset[0] = 24;
        (raw, peer)
    }

    #[test]
    fn cropped_nv12_keeps_both_planes_alive_until_released() {
        let (mut raw, mut peer) = image();
        raw.objects[0].modifier = 0x0100_0000_0000_0001;
        // SAFETY: image transfers a fresh socket endpoint into the object.
        let [y, uv] = unsafe { raw.into_planes((5, 3)) }.unwrap();
        assert_eq!((y.width, y.height, y.format), (5, 3, R8));
        assert_eq!((uv.width, uv.height, uv.format), (3, 2, GR88));
        assert_eq!((uv.pitch, uv.offset), (8, 24));
        assert_eq!(uv.modifier, 0x0100_0000_0000_0001);
        assert_ne!(y.file.as_raw_fd(), uv.file.as_raw_fd());
        drop(y);
        let err = peer.read(&mut [0]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        drop(uv);
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn separate_objects_release_independently() {
        let (mut raw, mut y_peer) = image();
        let (file, mut uv_peer) = object(14);
        raw.count = 2;
        raw.objects[1] = file;
        raw.layout[1].index[0] = 1;
        raw.layout[1].offset[0] = 0;
        // SAFETY: both fds are fresh socket endpoints owned by raw.
        let [y, uv] = unsafe { raw.into_planes((5, 3)) }.unwrap();
        drop(uv);
        assert_eq!(uv_peer.read(&mut [0]).unwrap(), 0);
        let err = y_peer.read(&mut [0]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        drop(y);
        assert_eq!(y_peer.read(&mut [0]).unwrap(), 0);
    }

    fn rejected(alter: impl FnOnce(&mut Descriptor)) {
        let (mut raw, mut peer) = image();
        alter(&mut raw);
        // SAFETY: the only distinct fd is the socket supplied by image.
        assert!(unsafe { raw.into_planes((5, 3)) }.is_none());
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn rejects_bad_plane_bounds_and_layouts_without_leaking_descriptors() {
        rejected(|r| r.objects[0].size = 37);
        rejected(|r| r.objects[0].modifier = INVALID_MODIFIER);
        rejected(|r| r.width = 4);
        rejected(|r| r.height = 2);
        rejected(|r| r.fourcc = u32::from_le_bytes(*b"P010"));
        rejected(|r| r.layers = 3);
        rejected(|r| r.layout[0].planes = 2);
        rejected(|r| r.layout[0].format = GR88);
        rejected(|r| r.layout[1].pitch[0] = 5);
        rejected(|r| r.layout[1].offset[0] = 20);
        rejected(|r| r.layout[1].offset[0] = u32::MAX);
        rejected(|r| r.layout[1].index[0] = u32::MAX);
        rejected(|r| r.count = u32::MAX);
        rejected(|r| {
            r.count = 2;
            r.objects[1].fd = r.objects[0].fd;
        });
    }
}
