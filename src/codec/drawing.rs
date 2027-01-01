//! Move pictures between asynchronous codec jobs and the movie queue.
use super::{Drawn, Media, Pixels};

#[derive(Default)]
pub(crate) struct Hardware {
    pub enabled: bool,
    #[cfg(any(windows, target_os = "linux"))]
    pub direct: crate::hardware::direct::Direct,
}

impl Hardware {
    fn for_job(&self) -> Self {
        Self {
            enabled: false,
            #[cfg(any(windows, target_os = "linux"))]
            direct: crate::hardware::direct::Direct {
                requested: self.direct.requested,
                current: None,
            },
        }
    }
}

impl Media {
    /// Empty media with the properties that matter for a decoded picture.
    pub(crate) fn apart(&self) -> Self {
        Self {
            w: self.w,
            h: self.h,
            fps: self.fps,
            signal: self.signal,
            card: self.card,
            hardware: self.hardware.for_job(),
            recovery: self.recovery,
            capture_info: self.capture_info,
            ..Self::default()
        }
    }
}

impl Media {
    pub(crate) fn repeat_picture(&mut self) -> Option<()> {
        #[cfg(any(windows, target_os = "linux"))]
        self.repeated_frame()?;
        Some(())
    }

    pub(crate) fn previous_picture(&mut self) -> Option<Pixels> {
        let mut frames = std::mem::take(&mut self.frames);
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(previous) = self.last_direct() {
            return Some(previous);
        }
        Some(Pixels::Ready(Drawn {
            pixels: frames.pop()?,
            native: self.native,
        }))
    }

    pub(crate) fn show_picture(&mut self, pixels: Pixels) -> Option<()> {
        #[cfg(any(windows, target_os = "linux"))]
        if self.hardware.direct.requested
            && let Pixels::Direct(frame) = &pixels
        {
            self.accept_direct(frame);
            return Some(());
        }
        let drawn = pixels.draw()?;
        self.native = drawn.native;
        self.frames = vec![drawn.pixels];
        Some(())
    }
}

/// Preserve hardware frames encountered before their presentation time.
/// Never retain an arbitrary decoder closure in the reorder queue.
#[derive(Clone)]
pub(crate) enum Queued {
    Bytes(Drawn),
    #[cfg(any(windows, target_os = "linux"))]
    Shared(crate::hardware::direct::DirectFrame),
}

impl Queued {
    pub(crate) fn new(pixels: Pixels, ahead: usize) -> Option<Self> {
        // Leave the decoder room for references even with bad timestamps.
        #[cfg(any(windows, target_os = "linux"))]
        if ahead < 2
            && let Pixels::Direct(frame) = pixels
        {
            return Some(Self::Shared(frame));
        }
        let _ = ahead;
        pixels.draw().map(Self::Bytes)
    }

    pub(crate) fn into_pixels(self) -> Pixels {
        match self {
            Self::Bytes(d) => Pixels::Ready(d),
            #[cfg(any(windows, target_os = "linux"))]
            Self::Shared(frame) => Pixels::Direct(frame),
        }
    }
}

impl Hardware {
    pub(crate) fn ahead(&self) -> usize {
        #[cfg(windows)]
        if self.direct.requested {
            return 2;
        }
        crate::hardware::AHEAD
    }
}
