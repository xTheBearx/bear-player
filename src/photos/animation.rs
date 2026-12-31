//! Play large animations from a single frame window and a timing index.

use super::{Media, budget, index};

pub(crate) struct Animation {
    render: Box<dyn FnMut(usize) -> Option<Media> + Send + Sync>,
}

impl Animation {
    /// Small sequences stay eager. Only decoded frames count here. The
    /// compressed input, decoder workspace and queue have separate limits.
    pub(crate) fn needed(
        size: (u32, u32),
        depth: u8,
        count: usize,
        playback: bool,
    ) -> Option<bool> {
        let (w, h) = size;
        budget(w, h, depth, 1)?;
        if !(1..=100_000).contains(&count) {
            return None;
        }
        let stride = if depth > 8 { 12 } else { 4 };
        let bytes = u64::from(w) * u64::from(h) * stride;
        Some(playback && count > 1 && bytes * count as u64 > 8 << 20)
    }

    pub(crate) fn start(
        delays: impl Iterator<Item = f64>,
        mut render: impl FnMut(usize) -> Option<Media> + Send + Sync + 'static,
    ) -> Option<Media> {
        let mut starts = Vec::new();
        let mut end = 0.;
        for delay in delays {
            if !delay.is_finite() || delay < 0. {
                return None;
            }
            starts.push(end);
            end += if delay == 0. { 0.1 } else { delay };
        }
        index::active()?;
        let mut media = render(0)?;
        media.fps = starts.len() as f64 / end;
        media.timeline = crate::timing::Timeline::from_display_times(starts, end)?;
        media.photos.animation = Some(Self {
            render: Box::new(render),
        });
        Some(media)
    }
}

impl Media {
    pub(crate) fn prepare_animation(&mut self, i: usize) -> Result<(), String> {
        let starts = self.timeline.display_times().0;
        let last = starts.len().checked_sub(1).ok_or("Empty animation")?;
        let i = i.min(last);
        if i == self.origin && !self.frames.is_empty() {
            return Ok(());
        }
        let missing = "Missing animation";
        let animation = self.photos.animation.as_mut().ok_or(missing)?;
        let frame = (animation.render)(i).ok_or("Cannot decode animation")?;
        let depth = |m: &Media| m.photo.as_ref().map(|photo| photo.depth);
        if (self.w, self.h, depth(self)) != (frame.w, frame.h, depth(&frame)) {
            return Err("Animation dimensions or sample depth changed".into());
        }
        self.frames = frame.frames;
        self.photo = frame.photo;
        self.origin = i;
        Ok(())
    }
}
