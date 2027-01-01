//! Select direct or software presentation for a hardware video frame.

use super::{Sheet, Surface};
use crate::Media;
use crate::codec::Shot;
use crate::color::Signal;
#[cfg(any(windows, target_os = "linux"))]
use crate::hardware::direct::DirectFrame;
use crate::pool::{Crew, Ticket};

type Size = (usize, usize);
type Offer = Option<(Size, Signal)>;

impl Media {
    /// Some containers declare the video size only at the first frame.
    pub(crate) fn surface_target(&mut self, size: Size) -> Self {
        if self.w == 0 {
            (self.w, self.h) = size;
        }
        self.apart()
    }

    pub(crate) fn offer(&self, size: Size, signal: Signal, ok: bool) -> Offer {
        #[cfg(any(windows, target_os = "linux"))]
        let enabled = self.hardware.direct.requested;
        #[cfg(not(any(windows, target_os = "linux")))]
        let enabled = false;
        (enabled && ok && size == (self.w, self.h)).then_some((size, signal))
    }
}

/// Start normal readback immediately, unless a shared surface is possible.
/// A failed export falls back on the same worker with the same surface.
pub(crate) fn deliver(
    surface: Surface,
    crew: &Crew,
    (wanted, mut shot, offer): (bool, Shot, Offer),
    draw: impl FnOnce(Sheet) -> Option<Media> + Send + 'static,
) -> Option<Ticket<Shot>> {
    let depth = surface.0.pool.shape.depth;
    let supported = depth == 8 || (cfg!(windows) && depth == 10);
    let offer = offer.filter(|_| wanted && shot.field.is_none() && supported);
    let reading = if wanted && offer.is_none() {
        Some(surface.read()?)
    } else {
        None
    };
    Some(crew.run(move |_| {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some((size, signal)) = offer
            && let Some(frame) = DirectFrame::export(&surface, size, signal)
        {
            shot.pixels = Some(crate::codec::Pixels::Direct(frame));
            return Some(shot);
        }
        shot.show(wanted, move || {
            let get = || surface.read()?();
            draw(reading.map_or_else(get, |r| r())?)
        })?;
        Some(shot)
    }))
}
