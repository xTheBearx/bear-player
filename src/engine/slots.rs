//! Recycle bounded hardware surface leases independently of the decoder lock.

use std::sync::{
    Mutex,
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Duration;

const CAPACITY: usize = 2;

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
    pub(super) fn take(&self, timeout: Duration) -> Option<Slot> {
        let free = self.free.lock().unwrap();
        if timeout.is_zero() {
            free.try_recv().ok()?;
        } else {
            free.recv_timeout(timeout).ok()?;
        }
        Some(Slot(self.back.clone()))
    }
}
