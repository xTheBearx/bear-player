//! Deterministic back pressure and cancellation checks without real disk stalls.

use super::*;

fn idle() -> Work {
    Box::new(|| Box::new(|_| ()))
}

#[test]
fn slow_write_never_blocks_submission_or_leaves_stale_checkpoints() {
    let mut worker = Storage::default();
    let (release, blocked) = mpsc::channel();
    let delayed: Work = Box::new(move || {
        blocked.recv().unwrap();
        Box::new(|_| ())
    });
    worker.queue(Kind::Save, delayed).unwrap();
    for _ in 0..100 {
        worker.queue(Kind::History, idle()).unwrap();
    }
    assert_eq!(worker.pending.len(), 1);
    assert!(worker.poll().unwrap().is_none());
    worker.queue(Kind::Privacy, idle()).unwrap();
    assert_eq!(worker.pending.len(), 1);
    assert!(worker.privacy_busy());
    release.send(()).unwrap();
}

#[test]
fn cancellation_invalidates_running_and_pending_readers_only() {
    let mut worker = Storage::default();
    let token = worker.cancel.clone();
    worker.queue(Kind::Save, idle()).unwrap();
    for _ in 0..16 {
        worker.queue(Kind::Import, idle()).unwrap();
    }
    assert!(worker.queue(Kind::Import, idle()).is_err());
    worker.queue(Kind::Settings, idle()).unwrap();
    worker.cancel_reads();
    assert!(token.load(Ordering::Acquire));
    assert!(!worker.cancel.load(Ordering::Acquire));
    assert_eq!(worker.pending.len(), 1);
    assert!(worker.pending[0].0 == Kind::Settings);
}

pub(in crate::desktop) fn exercise(p: &mut Player, c: &mut WindowCanvas) {
    let paths = p.list.clone();
    let (resume, gate) = mpsc::channel();
    let slow = move |_: &AtomicBool| {
        gate.recv().unwrap();
        Ok(())
    };
    p.read_queue(true, slow, |_, ()| panic!("obsolete reply"))
        .unwrap();
    p.action(Action::Menu(Menu::Files), c).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Files));
    p.let_go();
    p.action(Action::Hide, c).unwrap();
    p.storage_tick();
    assert_eq!(p.list, paths);
    p.cancel_import();
    resume.send(()).unwrap();
    p.drain_storage().unwrap();
    assert_eq!(p.list, paths);
}
