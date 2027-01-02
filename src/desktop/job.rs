//! Publish a single desktop result before waking the SDL thread.
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub(super) fn spawn<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Receiver<T>> {
    let (send, receive) = channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // Drop locals in reverse order. Even a panic must disconnect the
            // sender before waking the receiver, or it can sleep forever.
            let _wake = crate::wake::on_drop();
            let output = send;
            let _ = output.send(work());
        })?;
    Ok(receive)
}

// A join handle may not report finished until after a worker's final wake.
// A reply or disconnection is observable immediately, without a blocking join.
pub(super) fn take<T>(slot: &mut Option<Receiver<T>>) -> Option<Result<T, TryRecvError>> {
    let result = slot.as_ref()?.try_recv();
    if matches!(result, Err(TryRecvError::Empty)) {
        return None;
    }
    *slot = None;
    Some(result)
}

#[test]
fn a_reply_and_an_interrupted_job_are_each_consumed_once() {
    let (tx, rx) = channel();
    let mut pending = Some(rx);
    assert_eq!(take(&mut pending), None);
    tx.send(7).unwrap();
    assert_eq!(take(&mut pending), Some(Ok(7)));
    assert_eq!(take(&mut pending), None);

    let (tx, rx) = channel::<u8>();
    let mut failed = Some(rx);
    drop(tx);
    assert_eq!(take(&mut failed), Some(Err(TryRecvError::Disconnected)));
    assert_eq!(take(&mut failed), None);
}
