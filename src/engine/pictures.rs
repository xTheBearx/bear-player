//! Budget decoded pictures and advance their colour data together.

use super::*;
use bear_player::Photo;

impl Description {
    pub(super) fn frame_bytes(&self) -> usize {
        // Charge for a full opacity plane even if some frames are opaque.
        let stride = match self.photo_depth {
            None => 3,
            Some(1..=8) => 4,
            Some(_) => 12,
        };
        self.w * self.h * stride
    }

    pub(super) fn queue_capacity(&self) -> usize {
        (48 * 1024 * 1024 / self.frame_bytes().max(1)).clamp(1, 6)
    }
}

fn extra(photo: &Photo) -> usize {
    photo.alpha.len() + photo.rgba16.len() * 2
}

impl Playback {
    pub(super) fn clear_pictures(&mut self) {
        self.output.frames.clear();
        self.wish.lock().unwrap().spare = Vec::new();
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.output.direct = None;
        }
        self.output.planes = None;
        self.output.photo = None;
        self.output.shown = None;
        self.output.info = None;
    }

    pub fn bytes(&self) -> usize {
        let queued = self.queue.iter().map(|im| {
            let bytes = im.photo.as_ref().map_or(0, extra);
            im.pixels.len() + bytes
        });
        #[cfg(any(windows, target_os = "linux"))]
        let surfaces = self.surface_bytes();
        #[cfg(not(any(windows, target_os = "linux")))]
        let surfaces = 0;
        surfaces
            + self.wish.lock().unwrap().spare.capacity()
            + self.output.frames.iter().map(Vec::len).sum::<usize>()
            + self.output.photo.as_ref().map_or(0, extra)
            + queued.sum::<usize>()
            + self.output.samples.bytes()
    }

    pub(super) fn show_through(&mut self, target: usize) {
        while self
            .queue
            .front()
            .is_some_and(|image| image.index <= target)
        {
            let image = self.queue.pop_front().unwrap();
            if let Some(last) = self.output.shown {
                self.stats.dropped += image.index.saturating_sub(last + 1) as u64;
            }
            self.output.info = image.info;
            self.output.shown = Some(image.index);
            self.output.first_field = image.field;
            self.output.planes = image.planes;
            self.output.photo = image.photo;
            #[cfg(any(windows, target_os = "linux"))]
            {
                self.output.direct = image.direct;
            }
            let retired = self.output.frames.pop();
            self.output.frames.clear();
            self.output.frames.push(image.pixels);
            if let Some(pixels) = retired {
                self.recycle(pixels);
            }
        }
    }

    fn recycle(&self, pixels: Vec<u8>) {
        // A single 4K RGB picture fits. Never hold up playback for the relay.
        if self.isolated()
            && !self.source.still
            && self.source.photo_depth.is_none()
            && !pixels.is_empty()
            && pixels.capacity() <= 24 << 20
            && let Ok(mut wish) = self.wish.try_lock()
            && wish.spare.is_empty()
        {
            wish.spare = pixels;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn slide_detection_uses_decoded_frames_and_retains_animation_timing() {
        let path = Path::new("download.bin");
        let mut m = Media::default();
        m.photo = Some(Photo {
            depth: 8,
            ..Default::default()
        });
        m.frames = vec![vec![0; 3]];
        assert!(slide_time(&mut m, path, 3.));
        assert_eq!(m.duration(), 3.);
        m.frames.push(vec![255; 3]);
        let times = bear_player::Timeline::from_display_times;
        m.timeline = times(vec![0., 0.1], 0.4).unwrap();
        assert!(!slide_time(&mut m, path, 5.));
        assert_eq!(m.duration(), 0.4);
        assert_eq!(m.timeline.frame(0.15, m.fps), 1);
    }

    #[test]
    fn only_retired_worker_storage_can_be_reused_and_seeks_release_it() {
        let d = Description::new(&Media::default(), false);
        let (mut m, _, _) = Playback::channel(d, Default::default(), vec![]);
        m.recycle(vec![255; 3]);
        assert_eq!(m.bytes(), 0);
        m.metadata.isolated = true;
        for index in 0..3 {
            m.queue.push_back(Image {
                index,
                pixels: vec![index as u8; 3],
                ..Image::default()
            });
        }
        m.show_through(0);
        assert_eq!(m.bytes(), 9);
        let first = m.output.frames[0].as_ptr();
        m.show_through(1);
        assert_eq!(m.bytes(), 9);
        assert_eq!(m.wish.lock().unwrap().spare.as_ptr(), first);
        assert_eq!(m.output.frames[0], [1; 3]);
        m.show_through(2);
        assert_eq!(m.bytes(), 6);
        m.seek(0.);
        assert_eq!(m.bytes(), 0);
    }

    #[test]
    fn precision_counts_toward_the_queue_and_the_displayed_frame() {
        let mut d = Description::new(&Media::default(), true);
        d.w = 2048;
        d.h = 2048;
        assert_eq!(d.queue_capacity(), 4);
        d.photo_depth = Some(8);
        assert_eq!(d.queue_capacity(), 3);
        d.photo_depth = Some(16);
        assert_eq!(d.queue_capacity(), 1);
        let (mut m, _, _) = Playback::channel(d, Default::default(), vec![]);
        m.queue.push_back(Image {
            photo: Some(Photo {
                depth: 16,
                alpha: vec![128],
                rgba16: Arc::from([1, 2, 3, 0x8080]),
            }),
            pixels: vec![0; 3],
            ..Image::default()
        });
        assert_eq!(m.bytes(), 12);
        m.show_through(0);
        assert_eq!(m.bytes(), 12);
        m.seek(0.);
        assert_eq!(m.bytes(), 0);
        assert!(m.output.photo.is_none());
    }
}
