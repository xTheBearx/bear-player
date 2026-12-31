//! Keep the VA surface leased while the OpenGL renderer uses its DMA buffers.
//! Only the trusted in-process player requests a direct picture.

use super::Surface;
use crate::codec::{Drawn, Pixels};
use crate::color::{Chroma, Signal};
use crate::{Card, Media, Planes};
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// One plane in an exported DRM PRIME image.
pub struct DmaPlane {
    pub file: OwnedFd,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub offset: u32,
    pub pitch: u32,
    pub modifier: u64,
}

struct Lease {
    dma: [DmaPlane; 2],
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

    pub fn buffers(&self) -> &[DmaPlane; 2] {
        &self.0.dma
    }

    pub fn planes(&self) -> Planes {
        Planes::new(8, Chroma::C420, self.0.signal, self.0.size)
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
            native: Some((8, Chroma::C420, self.0.signal)),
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
        self.native = Some((8, Chroma::C420, frame.0.signal));
        self.hardware.direct.current = Some(frame.clone());
        self.frames = vec![Vec::new()];
    }
}

#[cfg(test)]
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
