//! Borrow D3D11 NV12 and P010 textures without mapping their pixels.
//! All renderer calls and the keyed mutex guard stay on the SDL thread.
use super::*;
use bear_player::DirectFrame;
use std::os::windows::io::AsRawHandle;

#[cfg(test)]
mod tests;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const DEVICE1: Guid = Guid(
    0xa04bfb29,
    0x08ef,
    0x43d6,
    [0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6, 0x86],
);
const TEXTURE2D: Guid = Guid(
    0x6f15aaf2,
    0xd208,
    0x4e89,
    [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
);
const KEYED_MUTEX: Guid = Guid(
    0x9d8e1289,
    0xd7b3,
    0x465f,
    [0x81, 0x26, 0x25, 0x0e, 0x34, 0x9a, 0xf8, 0x5d],
);

type Size = (usize, usize);
type Desc = [u32; 11];
type Result<T> = std::result::Result<T, String>;

// The device and texture interfaces both derive from IUnknown.
fn query(source: &Object, id: &Guid) -> Result<Object> {
    object(
        |out| unsafe {
            // SAFETY: QueryInterface takes a GUID and an output pointer.
            call!(source.0, 0, id => *const Guid, out => *mut Pointer)
        },
        "query the shared video interface",
    )
}

fn open(device: &Object, frame: &DirectFrame) -> Result<Object> {
    let d = query(device, &DEVICE1)?;
    let handle = frame.texture().handle().as_raw_handle();
    object(
        |out| unsafe {
            // SAFETY: OpenSharedResource1 borrows the frame's live NT handle.
            call!(d.0, 48, handle => Pointer, &TEXTURE2D => *const Guid,
                out => *mut Pointer)
        },
        "open the shared video texture",
    )
}

fn formats(desc: Desc, size: Size, depth: usize) -> Result<[u32; 2]> {
    let [
        w,
        h,
        mips,
        count,
        fmt,
        samples,
        quality,
        usage,
        bind,
        cpu,
        misc,
    ] = desc;
    let geometry = [w, h].iter().all(|&n| n > 0 && n.is_multiple_of(2));
    let single = (mips, count, samples, quality) == (1, 1, 1, 0);
    let shared = (usage, cpu, bind & 8, misc & 0x900) == (0, 0, 8, 0x900);
    if !(geometry && single && shared && (w as usize, h as usize) == size) {
        return Err("Unexpected shared video texture layout".into());
    }
    match (fmt, depth) {
        (103, 8) => Ok([61, 49]),  // NV12, R8_UNORM and R8G8_UNORM
        (104, 10) => Ok([56, 35]), // P010, R16_UNORM and R16G16_UNORM
        _ => Err("Unexpected shared video texture format".into()),
    }
}

fn view(device: &Object, texture: &Object, format: u32) -> Result<Object> {
    // A TEXTURE2D view of mip 0. The view format selects Y or UV.
    let desc = [format, 4, 0, 1, 0, 0];
    object(
        |out| unsafe {
            // SAFETY: CreateShaderResourceView copies the descriptor.
            call!(device.0, 7, texture.0 => Pointer,
                desc.as_ptr() => *const u32, out => *mut Pointer)
        },
        "sample the shared video texture",
    )
}

/// Each texture starts with key 0. Once published it always uses key 1.
struct Access {
    mutex: Object,
}

impl Access {
    fn acquire(mutex: Object) -> Result<Self> {
        // SAFETY: the object is an IDXGIKeyedMutex. Never wait in SDL.
        let status = unsafe { call!(mutex.0, 8, 1 => u64, 0 => u32) };
        // WAIT_TIMEOUT and WAIT_ABANDONED are positive HRESULTs.
        if status != 0 {
            return Err(format!("Video texture unavailable ({status:#x})"));
        }
        Ok(Self { mutex })
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: Access exists only for a successful AcquireSync.
        unsafe { call!(self.mutex.0, 9, 1 => u64) };
    }
}

pub(super) struct Picture {
    views: [Object; 2],
    _access: Access,
    frame: DirectFrame,
}

impl Picture {
    fn new(device: &Object, frame: &DirectFrame) -> Result<Self> {
        let texture = open(device, frame)?;
        let mut desc: Desc = [0; 11];
        // SAFETY: GetDesc writes the eleven u32 fields of a TEXTURE2D_DESC.
        unsafe { call!(texture.0, 10, desc.as_mut_ptr() => *mut u32; ()) };
        let [y, uv] = formats(desc, frame.size(), frame.depth())?;
        let access = Access::acquire(query(&texture, &KEYED_MUTEX)?)?;
        let make = |format| view(device, &texture, format);
        Ok(Self {
            views: [make(y)?, make(uv)?],
            _access: access,
            frame: frame.clone(),
        })
    }

    fn matches(&self, frame: &DirectFrame) -> bool {
        let current = self.frame.texture().handle();
        current.as_raw_handle() == frame.texture().handle().as_raw_handle()
    }
}

impl Device {
    pub fn import(&mut self, frame: &DirectFrame) -> Result<()> {
        if self.shared.as_ref().is_some_and(|v| v.matches(frame)) {
            return Ok(());
        }
        // Open both views before giving up the previous, drawable frame.
        let next = Picture::new(&self.device, frame)?;
        self.release_shared();
        self.planes.clear();
        self.shared = Some(next);
        Ok(())
    }

    pub fn release_shared(&mut self) {
        if let Some(old) = self.shared.take() {
            // SAFETY: submit prior draws and unbinds before ReleaseSync.
            unsafe { call!(self.context.0, 111; ()) };
            drop(old);
        }
    }

    pub(super) fn resume_upload(&mut self, same: bool) -> bool {
        self.release_shared();
        same && !self.planes.is_empty()
    }

    pub(super) fn views(&self) -> Result<[Pointer; 3]> {
        if let Some(shared) = &self.shared {
            let [y, uv] = &shared.views;
            return Ok([y.0, uv.0, uv.0]);
        }
        let first = self.planes.first().ok_or("No video planes")?;
        Ok([0, 1, 2].map(|i| self.planes.get(i).unwrap_or(first)[1].0))
    }

    pub(super) fn unbind_shared(&self) {
        if self.shared.is_some() {
            let empty = [null_mut::<c_void>(); 3];
            // SAFETY: these three slots are reserved above SDL's own slots.
            unsafe {
                call!(self.context.0, 8, PLANES => u32, 3 => u32,
                    empty.as_ptr() => *const Pointer; ());
            }
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.release_shared();
    }
}
