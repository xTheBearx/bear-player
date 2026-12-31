//! Decoding by the graphics card. The decoders of the program read the
//! headers and keep the references; what the card has to know of a picture is
//! written down by the `hardware` module of each of them. Finished pictures
//! can be exported directly or read back for ordinary playback.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) mod direct;
#[cfg(any(windows, test))]
mod sharing;
#[cfg(windows)]
pub use d3d11::SharedTexture;
#[cfg(windows)]
type DmaBuffers = Arc<SharedTexture>;
#[cfg(target_os = "linux")]
type DmaBuffers = [crate::hardware::direct::DmaPlane; 2];
use crate::Media;
mod offers;
pub(crate) use offers::deliver;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
#[cfg(windows)]
mod d3d11;
#[cfg(all(unix, not(target_os = "macos")))]
mod vaapi;

/// The ways to describe a picture. Each system has one of them.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Api {
    /// The Video Acceleration API of Linux.
    Va,
    /// DirectX Video Acceleration, with short slice descriptions.
    Dxva,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Avc,
    Hevc,
    Vp9,
    Av1,
}
/// What a decoder has to be made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub format: Format,
    pub w: usize,
    pub h: usize,
    pub depth: usize,
    /// Pictures the stream may keep, with the one being decoded.
    pub kept: usize,
}
impl Shape {
    /// Whether a decoder for this shape can take another. Frames of the
    /// newer formats may be smaller than the ones before.
    fn suits(&self, o: &Self) -> bool {
        let same = (self.format, self.depth) == (o.format, o.depth) && self.kept >= o.kept;
        let equal = (self.w, self.h) == (o.w, o.h);
        let less = self.w >= o.w && self.h >= o.h;
        same && (equal || less && matches!(self.format, Format::Vp9 | Format::Av1))
    }
}
/// A piece of the description of a picture. The numbers of the kinds are
/// those of the interface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Buffer {
    pub kind: u32,
    /// Equal elements in the data.
    pub count: usize,
    pub data: Vec<u8>,
}
/// A picture copied from the card: samples of luma, then pairs of chroma
/// samples at half the size.
pub(crate) struct Sheet {
    pub data: Vec<u8>,
    /// Bytes of a line in both planes.
    pub stride: usize,
    /// Where chroma begins.
    pub chroma: usize,
    /// Samples have two bytes, with the value in the upper bits.
    pub depth: usize,
}
/// Waits for the end of the work and gives the picture.
type Reading = Box<dyn FnOnce() -> Option<Sheet> + Send>;
/// A decoder on the card with a fixed set of pictures.
trait Machine: Send + Sync + std::panic::RefUnwindSafe {
    /// Begin to decode into a picture.
    fn submit(&self, slot: usize, buffers: &[Buffer]) -> Option<()>;
    /// Number by which descriptions refer to a picture.
    fn name(&self, slot: usize) -> u32;
    /// Ask for the samples of a picture after what was submitted so far.
    fn read(&self, slot: usize) -> Option<Reading>;
    #[cfg(any(windows, target_os = "linux"))]
    fn export(&self, _: usize, _: (usize, usize)) -> Option<DmaBuffers> {
        None
    }
}
/// A card, or what the system has instead.
trait Device: Send + Sync {
    fn name(&self) -> String;
    fn make(&self, shape: &Shape, count: usize) -> Option<Box<dyn Machine>>;
}
#[cfg(windows)]
use d3d11::devices;
#[cfg(all(unix, not(target_os = "macos")))]
use vaapi::devices;
#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn devices() -> Vec<Box<dyn Device>> {
    vec![]
}
#[cfg(windows)]
const API: Api = Api::Dxva;
#[cfg(not(windows))]
const API: Api = Api::Va;

/// The pictures of a decoder.
struct Pool {
    shape: Shape,
    /// Number of the device.
    device: usize,
    free: Mutex<Vec<usize>>,
    back: Condvar,
    machine: Box<dyn Machine>,
}
/// A picture on the card. It can be used again when nobody needs it.
#[derive(Clone)]
pub(crate) struct Surface(Arc<Owned>);
struct Owned {
    pool: Arc<Pool>,
    slot: usize,
}
impl Drop for Owned {
    fn drop(&mut self) {
        self.pool.free.lock().unwrap().push(self.slot);
        self.pool.back.notify_one()
    }
}
impl Surface {
    /// Number by which descriptions refer to it.
    pub fn name(&self) -> u32 {
        self.0.pool.machine.name(self.0.slot)
    }
    pub fn submit(&self, buffers: &[Buffer]) -> Option<()> {
        self.0.pool.machine.submit(self.0.slot, buffers)
    }
    /// Ask for the samples. The result waits for them.
    pub fn read(&self) -> Option<impl FnOnce() -> Option<Sheet> + Send + use<>> {
        let reading = self.0.pool.machine.read(self.0.slot)?;
        let kept = self.clone();
        Some(move || {
            let sheet = reading();
            drop(kept);
            sheet
        })
    }
    fn within(&self, pool: &Arc<Pool>) -> bool {
        Arc::ptr_eq(&self.0.pool, pool)
    }
}
/// Pictures which are decoded ahead of the one that is shown. States kept to
/// go back to may hold references longer.
pub(crate) const AHEAD: usize = 4;
#[derive(Default)]
struct State {
    pool: Option<Arc<Pool>>,
    /// Name of the device in use.
    device: String,
}
/// Decoding of one video by a card. Copies share the decoder.
#[derive(Clone)]
pub(crate) struct Session {
    devices: Arc<Vec<Box<dyn Device>>>,
    state: Arc<Mutex<State>>,
}
impl Session {
    /// None if the system has no such thing.
    pub fn new() -> Option<Self> {
        let mut devices = devices();
        // One of several cards, counted from 1.
        let one = std::env::var("BEAR_CARD").ok().and_then(|v| v.parse().ok());
        if let Some(n) = one.filter(|&n: &usize| n > 0) {
            devices = devices.into_iter().skip(n - 1).take(1).collect()
        }
        (!devices.is_empty()).then(|| Self {
            devices: Arc::new(devices),
            state: Default::default(),
        })
    }
    pub fn api(&self) -> Api {
        API
    }
    /// The device that decodes, once there is one.
    pub fn device(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        state.pool.as_ref().map(|_| state.device.clone())
    }
    fn pool(&self, shape: Shape) -> Option<Arc<Pool>> {
        let mut state = self.state.lock().unwrap();
        if let Some(p) = &state.pool
            && p.shape.suits(&shape)
        {
            return Some(p.clone());
        }
        state.pool = None;
        // Each picture under way may keep one that was given up.
        let count = shape.kept + 2 * AHEAD + 2;
        let mut devices = self.devices.iter().enumerate();
        let (machine, device, name) =
            devices.find_map(|(i, d)| Some((d.make(&shape, count)?, i, d.name())))?;
        let pool = Arc::new(Pool {
            shape,
            device,
            free: Mutex::new((0..count).rev().collect()),
            back: Condvar::new(),
            machine,
        });
        state.device = name;
        state.pool = Some(pool.clone());
        Some(pool)
    }
    /// A picture to decode into. The decoder is made anew if the shape is
    /// another one. None if the card cannot do that.
    pub fn surface(&self, shape: Shape) -> Option<Surface> {
        let pool = self.pool(shape)?;
        let free = pool.free.lock().unwrap();
        // Jobs give theirs back when they have read them. States to go back
        // to do so only when the caller has taken the results before this.
        let wait = Duration::from_millis(20);
        let (mut free, _) = pool
            .back
            .wait_timeout_while(free, wait, |f| f.is_empty())
            .unwrap();
        // The one unused for the longest time.
        let slot = (!free.is_empty()).then(|| free.remove(0))?;
        drop(free);
        Some(Surface(Arc::new(Owned { pool, slot })))
    }
    /// Whether the current decoder can refer to a picture. VA-API also knows
    /// those of decoders before it on the same device.
    pub fn owns(&self, s: &Surface) -> bool {
        let state = self.state.lock().unwrap();
        let now = state.pool.as_ref();
        now.is_some_and(|p| {
            let (a, b) = (&p.shape, &s.0.pool.shape);
            let same = (a.format, a.depth) == (b.format, b.depth) && p.device == s.0.pool.device;
            s.within(p) || API == Api::Va && same
        })
    }
}
mod sheet;
/// A number that tells the pictures sent through Direct3D apart. Not 0.
pub(crate) fn report() -> u32 {
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % (u32::MAX - 1) + 1
}
/// Names of the devices that can decode, for reports.
pub fn names() -> Vec<String> {
    devices().iter().map(|d| d.name()).collect()
}

/// Writes structures of C. Numbers are little endian on all systems the
/// interfaces exist for.
#[derive(Default)]
pub(crate) struct Bytes(pub Vec<u8>);
impl Bytes {
    pub fn b(&mut self, v: usize) -> &mut Self {
        self.0.push(v as u8);
        self
    }
    /// Signed bytes and others.
    pub fn i(&mut self, v: i32) -> &mut Self {
        self.0.push(v as u8);
        self
    }
    pub fn w(&mut self, v: i32) -> &mut Self {
        self.0.extend((v as u16).to_le_bytes());
        self
    }
    pub fn d(&mut self, v: u32) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    pub fn many(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend(v);
        self
    }
    /// Zeros, for reserved fields and gaps.
    pub fn skip(&mut self, n: usize) -> &mut Self {
        self.0.resize(self.0.len() + n, 0);
        self
    }
    /// Zeros up to a multiple of a size.
    pub fn align(&mut self, n: usize) -> &mut Self {
        self.0.resize(self.0.len().next_multiple_of(n), 0);
        self
    }
    /// The finished structure, whose size is known.
    pub fn done(&mut self, size: usize) -> Vec<u8> {
        assert_eq!(self.0.len(), size, "structure of the wrong size");
        std::mem::take(&mut self.0)
    }
}
/// A unit without the zeros that may follow it in a stream.
pub(crate) fn trimmed(unit: &[u8]) -> Vec<u8> {
    let n = unit.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
    unit[..n].to_vec()
}
/// Join fields of the given widths, the lowest first.
pub(crate) fn pack(fields: &[(usize, u32)]) -> u32 {
    let mut at = 0;
    let mut out = 0;
    for &(v, n) in fields {
        out |= (v as u32 & ((1 << n) - 1)) << at;
        at += n
    }
    out
}
/// Slices with start codes and their short descriptions for Direct3D.
#[derive(Default)]
pub(crate) struct Slices {
    data: Vec<u8>,
    control: Bytes,
    count: usize,
}
impl Slices {
    pub fn push(&mut self, start: &[u8], data: &[u8]) {
        let at = self.data.len();
        self.data.extend(start);
        self.data.extend(data);
        let size = self.data.len() - at;
        self.control.d(at as u32).d(size as u32).w(0);
        self.count += 1
    }
    /// The buffers for the descriptions and the data.
    pub fn done(mut self) -> [Buffer; 2] {
        // The last slice takes the padding.
        let more = self.data.len().next_multiple_of(128) - self.data.len();
        self.data.resize(self.data.len() + more, 0);
        if let Some(at) = self.control.0.len().checked_sub(6) {
            let size = &mut self.control.0[at..at + 4];
            let n = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) + more as u32;
            size.copy_from_slice(&n.to_le_bytes())
        }
        [
            Buffer {
                kind: 5,
                count: self.count,
                data: self.control.0,
            },
            Buffer {
                kind: 6,
                count: 1,
                data: self.data,
            },
        ]
    }
}
impl Buffer {
    pub fn one(kind: u32, data: Vec<u8>) -> Self {
        Self {
            kind,
            count: 1,
            data,
        }
    }
}
