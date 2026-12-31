//! Reserve at most two pending surface leases for local hardware playback.

use super::*;

const CAPACITY: usize = 2;
const WAIT: Duration = if cfg!(windows) {
    Duration::from_millis(100)
} else {
    Duration::ZERO
};

/// Only the decoder receives. Dropping a queued picture returns its token
/// without needing the decoder lock, even during cancellation or shutdown.
pub(super) struct Slots {
    free: Mutex<Receiver<()>>,
    back: SyncSender<()>,
}

impl Default for Slots {
    fn default() -> Self {
        let (back, free) = mpsc::sync_channel(CAPACITY);
        for _ in 0..CAPACITY {
            back.try_send(()).unwrap();
        }
        Self {
            free: Mutex::new(free),
            back,
        }
    }
}

pub(super) struct Slot(SyncSender<()>);

impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

impl Slots {
    fn take(&self, timeout: Duration) -> Option<Slot> {
        let free = self.free.lock().unwrap();
        if timeout.is_zero() {
            free.try_recv().ok()?;
        } else {
            free.recv_timeout(timeout).ok()?;
        }
        Some(Slot(self.back.clone()))
    }
}

impl Wish {
    fn pool(&self, live: bool) -> Option<Arc<Slots>> {
        if live || !self.direct || !self.decode || self.card != Card::Any {
            return None;
        }
        self.slots.clone()
    }
}

/// Keep the wish lock available for seeks and settings during the wait.
/// Time blocked by the playback queue is not part of decoding time.
pub(super) fn reserve(
    wish: &Mutex<Wish>,
    live: bool,
    decode_started: &mut Instant,
) -> Option<Slot> {
    let pool = wish.lock().unwrap().pool(live)?;
    let before = Instant::now();
    let slot = pool.take(WAIT);
    *decode_started += before.elapsed();
    let current = wish.lock().unwrap().pool(live)?;
    slot.filter(|_| Arc::ptr_eq(&pool, &current))
}

impl Playback {
    pub fn prefer_direct(&mut self, on: bool) {
        let mut wish = self.wish.lock().unwrap();
        wish.direct = on && !self.source.still && !self.source.live && wish.slots.is_some();
    }

    /// A failed import disables sharing for this playback, including seeks.
    pub fn stop_direct(&mut self) {
        let mut wish = self.wish.lock().unwrap();
        wish.direct = false;
        wish.slots = None;
    }

    pub(super) fn surface_bytes(&self) -> usize {
        let pending = self.queue.iter().filter(|i| i.direct.is_some()).count();
        (pending + usize::from(self.output.direct.is_some())) * self.source.w * self.source.h * 4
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
        let take = |p: &Playback| reserve(&p.wish, false, &mut Instant::now());
        assert!(take(&p).is_none());
        p.wish.lock().unwrap().slots = Some(Arc::default());
        assert!(take(&p).is_none());
        p.prefer_direct(true);
        assert!(take(&p).is_some());
        p.stop_direct();
        p.seek(1.);
        p.prefer_direct(true);
        assert!(take(&p).is_none());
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
        assert!(wish.pool(true).is_none());
        let slots = wish.pool(false).unwrap();
        let take = || slots.take(Duration::ZERO);
        for index in 0..2 {
            p.queue.push_back(Image {
                index,
                _slot: Some(take().unwrap()),
                ..Image::default()
            });
        }
        assert!(take().is_none());
        p.show_through(0);
        let first = take().unwrap();
        assert!(take().is_none());
        p.seek(0.);
        assert!(take().is_some());
        drop(first);
    }

    #[test]
    fn full_queue_times_out_and_recycles_after_drop() {
        let slots = Slots::default();
        let first = slots.take(Duration::ZERO).unwrap();
        let _second = slots.take(Duration::ZERO).unwrap();
        assert!(slots.take(Duration::from_millis(1)).is_none());
        drop(first);
        let _again = slots.take(Duration::ZERO).unwrap();
        assert!(slots.take(Duration::ZERO).is_none());
    }

    #[test]
    fn seek_returns_a_token_to_the_waiting_producer() {
        let desc = Description::new(&Media::default(), false);
        let (mut p, ..) = Playback::channel(desc, Default::default(), vec![]);
        let slots = Slots::default();
        let _busy = slots.take(Duration::ZERO).unwrap();
        p.queue.push_back(Image {
            _slot: slots.take(Duration::ZERO),
            ..Image::default()
        });
        let (send, ready) = mpsc::channel();
        std::thread::scope(|scope| {
            let waiting = &slots;
            let waiter = scope.spawn(move || {
                assert!(waiting.take(Duration::ZERO).is_none());
                send.send(()).unwrap();
                waiting.take(Duration::from_secs(2))
            });
            ready.recv().unwrap();
            p.seek(0.);
            let _lease = waiter.join().unwrap().unwrap();
            assert!(slots.take(Duration::ZERO).is_none());
        });
        assert!(slots.take(Duration::ZERO).is_some());
    }
}
