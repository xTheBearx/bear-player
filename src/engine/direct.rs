//! Reserve at most two pending surface leases for local hardware playback.

use super::*;

impl Wish {
    pub(super) fn reserve(&self, live: bool) -> Option<Arc<()>> {
        if live || !self.direct || !self.decode || self.card != Card::Any {
            return None;
        }
        let slots = self.slots.as_ref()?;
        // Only the producer adds references. Receivers only release them.
        // The owner's reference and two pending images use three in total.
        (Arc::strong_count(slots) < 3).then(|| slots.clone())
    }
}

impl Playback {
    pub fn prefer_direct(&mut self, on: bool) {
        let mut wish = self.wish.lock().unwrap();
        wish.direct = on && !self.still && !self.live && wish.slots.is_some();
    }

    /// A failed import disables sharing for this playback, including seeks.
    pub fn stop_direct(&mut self) {
        let mut wish = self.wish.lock().unwrap();
        wish.direct = false;
        wish.slots = None;
    }

    pub(super) fn surface_bytes(&self) -> usize {
        let pending = self.queue.iter().filter(|i| i.direct.is_some()).count();
        (pending + usize::from(self.direct.is_some())) * self.w * self.h * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_is_local_opt_in_and_import_failure_survives_seek() {
        let mut desc = Description::new(&Media::default(), false);
        desc.video = true;
        let (mut p, ..) = Playback::channel(desc, Default::default(), vec![]);
        p.keep_planes(Card::Any);
        p.decode_on_card(true);
        // A worker channel has no local surface pool.
        p.prefer_direct(true);
        let reserve = |p: &Playback| p.wish.lock().unwrap().reserve(false);
        assert!(reserve(&p).is_none());
        p.wish.lock().unwrap().slots = Some(Arc::default());
        assert!(reserve(&p).is_none());
        p.prefer_direct(true);
        assert!(reserve(&p).is_some());
        p.stop_direct();
        p.seek(1.);
        p.prefer_direct(true);
        assert!(reserve(&p).is_none());
    }

    #[test]
    fn pending_slots_follow_seek_cancellation_and_display() {
        let wish = Wish {
            card: Card::Any,
            decode: true,
            direct: true,
            slots: Some(Arc::default()),
            ..Default::default()
        };
        let desc = Description::new(&Media::default(), false);
        let (mut p, ..) = Playback::channel(desc, Default::default(), vec![]);
        assert!(wish.reserve(true).is_none());
        for index in 0..2 {
            p.queue.push_back(Image {
                index,
                _slot: Some(wish.reserve(false).unwrap()),
                ..Image::default()
            });
        }
        assert!(wish.reserve(false).is_none());
        p.show_through(0);
        let first = wish.reserve(false).unwrap();
        assert!(wish.reserve(false).is_none());
        p.seek(0.);
        assert!(wish.reserve(false).is_some());
        drop(first);
    }
}
