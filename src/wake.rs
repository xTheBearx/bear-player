//! Wake the single SDL event pump without passing job results through SDL.
//! Workers publish to their own channels before sending a coalesced SDL event.

use sdl2::event::{Event, EventSender, EventType};
use std::{cell::Cell, ptr::null_mut, sync::Mutex};

const CODE: i32 = i32::from_be_bytes(*b"BUIP");

struct Inbox {
    sender: EventSender,
    pending: bool,
    retried: bool,
    dirty: bool,
}

static INBOX: Mutex<Option<Inbox>> = Mutex::new(None);

thread_local! {
    static INVALID: Cell<bool> = const { Cell::new(false) };
}

/// Held by the driver while its SDL context is alive.
pub(crate) struct Registration;

impl Registration {
    pub(crate) fn start(ctx: &sdl2::Sdl) -> Result<Self, String> {
        let sender = ctx.event()?.event_sender();
        let mut slot = INBOX.lock().unwrap();
        if slot.is_some() {
            return Err("An SDL event pump is already registered".into());
        }
        *slot = Some(Inbox {
            sender,
            pending: false,
            retried: false,
            dirty: false,
        });
        INVALID.set(false);
        Ok(Self)
    }

    /// Acknowledge before draining the channels. A reply arriving during
    /// the drain must be allowed to enqueue another event for the next pass.
    pub(crate) fn begin(&self) {
        if let Some(inbox) = INBOX.lock().unwrap().as_mut() {
            inbox.pending = false;
            inbox.retried = false;
            if std::mem::take(&mut inbox.dirty) {
                invalidate();
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        *INBOX.lock().unwrap() = None;
    }
}

pub(crate) fn event() -> Event {
    Event::User {
        timestamp: 0,
        window_id: 0,
        type_: EventType::User as u32,
        code: CODE,
        data1: null_mut(),
        data2: null_mut(),
    }
}

pub(crate) fn marker(event: &Event) -> bool {
    matches!(event, Event::User {
        window_id: 0, type_, code: CODE, data1, data2, ..
    } if *type_ == EventType::User as u32 && data1.is_null() && data2.is_null())
}

fn signal(dirty: bool) {
    let mut slot = INBOX.lock().unwrap();
    let Some(inbox) = slot.as_mut() else { return };
    inbox.dirty |= dirty;
    if !inbox.pending {
        inbox.pending = true;
        // A full queue already has work to drain. Keep the pending bit
        // until the next pass even when the driver rejects this event.
        let _ = inbox.sender.push_event(event());
    }
}

/// Recover a pending notification missed while SDL entered its native wait.
/// The existing heartbeat never posts anything for an idle queue.
pub(crate) fn retry_pending() {
    if let Some(inbox) = INBOX.lock().unwrap().as_mut()
        && inbox.pending
        && !inbox.retried
    {
        inbox.retried = true;
        let _ = inbox.sender.push_event(event());
    }
}

pub(crate) fn notify() {
    signal(false);
}

pub(crate) fn changed() {
    signal(true);
}

/// A UI-thread change outside the normal visible-state comparison.
pub(crate) fn invalidate() {
    INVALID.set(true);
}

pub(crate) fn take_invalid() -> bool {
    INVALID.replace(false)
}

pub(crate) fn on_drop() -> impl Drop {
    struct Completion;
    impl Drop for Completion {
        fn drop(&mut self) {
            notify();
        }
    }
    Completion
}

#[test]
fn only_the_private_empty_user_event_is_a_wake() {
    let mut e = event();
    assert!(marker(&e));
    if let Event::User { code, .. } = &mut e {
        *code += 1;
    }
    assert!(!marker(&e));
    assert!(!marker(&Event::Quit { timestamp: 0 }));
}
