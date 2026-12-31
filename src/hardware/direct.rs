//! Keep decoder surfaces leased across presentation, redraws and captures.
//! Only the trusted in-process player requests a direct picture.

use super::Surface;
use crate::codec::{Drawn, Pixels};
use crate::color::{Chroma, Signal};
use crate::{Media, color::Card, color::Planes};
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// One plane in an exported DRM PRIME image.
#[cfg(target_os = "linux")]
pub struct DmaPlane {
    /// Owned DMA-BUF file descriptor. Keep the exporting frame alive during
    /// import and rendering.
    pub file: OwnedFd,
    /// Plane width in samples.
    pub width: u32,
    /// Plane height in sample rows.
    pub height: u32,
    /// DRM four-character format code for this plane.
    pub format: u32,
    /// Byte offset of the plane within its DMA buffer.
    pub offset: u32,
    /// Row stride in bytes.
    pub pitch: u32,
    /// DRM format modifier describing the memory layout.
    pub modifier: u64,
}

struct Lease {
    dma: super::DmaBuffers,
    surface: Surface,
    size: (usize, usize),
    signal: Signal,
}

/// Dropping the last clone lets the decoder reuse its surface.
#[derive(Clone)]
pub struct DirectFrame(Arc<Lease>);

impl DirectFrame {
    pub(super) fn export(
        surface: &Surface,
        size: (usize, usize),
        signal: crate::color::Signal,
    ) -> Option<Self> {
        let owned = &surface.0;
        let dma = owned.pool.machine.export(owned.slot, size)?;
        Some(Self(Arc::new(Lease {
            dma,
            surface: surface.clone(),
            size,
            signal,
        })))
    }

    /// Visible frame width and height in pixels.
    pub fn size(&self) -> (usize, usize) {
        self.0.size
    }

    /// Decoded sample precision in bits per component.
    pub fn depth(&self) -> usize {
        self.0.surface.0.pool.shape.depth
    }

    #[cfg(windows)]
    pub fn texture(&self) -> &super::SharedTexture {
        &self.0.dma
    }

    /// Borrow the luma and interleaved chroma planes for DMA-BUF import.
    #[cfg(target_os = "linux")]
    pub fn buffers(&self) -> &[DmaPlane; 2] {
        &self.0.dma
    }

    /// Describe the sample layout and colour signal without reading the GPU
    /// surface back into CPU memory.
    pub fn planes(&self) -> Planes {
        Planes::new(self.depth(), Chroma::C420, self.0.signal, self.size())
    }

    /// For an explicit snapshot or software fallback. Runs off the UI thread.
    pub fn rgb(&self) -> Option<Vec<u8>> {
        let (w, h) = self.0.size;
        let sheet = self.0.surface.read()?()?;
        self.planes().rgb(&sheet.planar([0, 0, w, h]), w, h)
    }

    pub(crate) fn draw(&self) -> Option<Drawn> {
        Some(Drawn {
            pixels: self.rgb()?,
            native: Some((self.depth(), Chroma::C420, self.0.signal)),
        })
    }
}

#[derive(Default)]
pub(crate) struct Direct {
    pub requested: bool,
    pub current: Option<DirectFrame>,
}

type Prepared = Result<Option<DirectFrame>, String>;

impl Media {
    /// Like prepare, but allow an exported movie surface in place of pixel
    /// bytes. On Some, frames holds an empty slot. Calling ordinary prepare
    /// for that frame materializes it again on the decoder thread.
    pub fn prepare_direct(&mut self, index: usize) -> Prepared {
        let can_share = self.hardware.enabled && self.card == Card::Any;
        self.hardware.direct.requested = can_share && self.movie.is_some();
        let result = self.prepare(index);
        self.hardware.direct.requested = false;
        result.map(|_| self.hardware.direct.current.clone())
    }

    pub(crate) fn repeated_frame(&mut self) -> Option<()> {
        if !self.hardware.direct.requested
            && let Some(frame) = &self.hardware.direct.current
        {
            let pixels = frame.rgb()?;
            self.hardware.direct.current = None;
            self.frames = vec![pixels];
        }
        Some(())
    }

    pub(crate) fn last_direct(&mut self) -> Option<Pixels> {
        self.hardware.direct.current.take().map(Pixels::Direct)
    }

    pub(crate) fn accept_direct(&mut self, frame: &DirectFrame) {
        self.native = Some((frame.depth(), Chroma::C420, frame.0.signal));
        self.hardware.direct.current = Some(frame.clone());
        self.frames = vec![Vec::new()];
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::codec::Shot;
    use crate::hardware::{Buffer, Format, Machine, Owned, Pool, Reading};
    use crate::hardware::{Shape, Sheet, deliver};
    use crate::pool::Crew;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake {
        reads: Arc<AtomicUsize>,
        sharing: bool,
    }

    impl Machine for Fake {
        fn submit(&self, _: usize, _: &[Buffer]) -> Option<()> {
            None
        }

        fn name(&self, _: usize) -> u32 {
            0
        }

        fn read(&self, _: usize) -> Option<Reading> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Some(Box::new(|| {
                Some(Sheet {
                    data: vec![16, 16, 235, 235, 128, 128],
                    stride: 2,
                    chroma: 4,
                    depth: 8,
                })
            }))
        }

        fn export(&self, _: usize, _: (usize, usize)) -> Option<[DmaPlane; 2]> {
            if !self.sharing {
                return None;
            }
            Some([2, 1].map(|side| DmaPlane {
                file: std::fs::File::open("/dev/null").unwrap().into(),
                width: side,
                height: side,
                format: 0,
                offset: 0,
                pitch: 2,
                modifier: 0,
            }))
        }
    }

    fn pool(sharing: bool, reads: Arc<AtomicUsize>) -> Arc<Pool> {
        Arc::new(Pool {
            shape: Shape {
                format: Format::Avc,
                w: 2,
                h: 2,
                depth: 8,
                kept: 1,
            },
            device: 0,
            free: Default::default(),
            back: Default::default(),
            machine: Box::new(Fake { reads, sharing }),
        })
    }

    fn picture(pool: &Arc<Pool>, field: Option<usize>) -> Pixels {
        let surface = Surface(Arc::new(Owned {
            pool: pool.clone(),
            slot: 0,
        }));
        let shot = Shot {
            field,
            ..Default::default()
        };
        let offer = Some(((2, 2), Signal::default()));
        let request = (true, shot, offer);
        let ticket = deliver(surface, &Crew::new(1), request, |sheet| {
            let mut m = Media {
                w: 2,
                h: 2,
                ..Media::default()
            };
            sheet.show(&mut m, (2, 2), Signal::default())?;
            Some(m)
        });
        ticket.unwrap().wait().unwrap().pixels.unwrap()
    }

    #[test]
    fn reordered_direct_pictures_avoid_readback_and_bound_their_leases() {
        use crate::codec::Queued;
        let reads = Arc::default();
        let pool = pool(true, Arc::clone(&reads));
        let image = Queued::new(picture(&pool, None), 0).unwrap();
        let mut m = Media::default();
        m.hardware.direct.requested = true;
        m.show_picture(image.clone().into_pixels()).unwrap();
        assert!(m.hardware.direct.current.is_some());
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        drop(m);
        let queued = Queued::new(image.into_pixels(), 2).unwrap();
        assert!(matches!(queued, Queued::Bytes(_)));
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        assert_eq!(*pool.free.lock().unwrap(), [0]);
    }

    #[test]
    fn sharing_defers_readback_and_holds_the_slot_across_seek() {
        let reads = Arc::default();
        let pool = pool(true, Arc::clone(&reads));
        let Pixels::Direct(frame) = picture(&pool, None) else {
            panic!("Expected a surface")
        };
        let mut media = Media::default();
        media.accept_direct(&frame);
        media.hardware.direct.requested = true;
        media.repeated_frame().unwrap();
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        assert!(media.frames[0].is_empty());
        media.hardware.direct.requested = false;
        media.repeated_frame().unwrap();
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        assert_eq!(media.frames[0].len(), 12);
        assert!(pool.free.lock().unwrap().is_empty());
        drop(frame);
        assert_eq!(*pool.free.lock().unwrap(), [0]);
    }

    #[test]
    fn field_or_unavailable_export_uses_ordinary_pixels() {
        for (share, field) in [(true, Some(0)), (false, None)] {
            let reads = Arc::default();
            let pool = pool(share, Arc::clone(&reads));
            let Pixels::Ready(data) = picture(&pool, field) else {
                panic!("Expected a software picture")
            };
            assert_eq!(data.pixels.len(), 12);
            assert_eq!(reads.load(Ordering::Relaxed), 1);
            assert_eq!(*pool.free.lock().unwrap(), [0]);
        }
    }
}
