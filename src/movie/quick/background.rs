//! Deliver the complete index before notifying the desktop.
use super::*;
use std::sync::mpsc;

impl Facts {
    fn from_media(path: &Path, m: &mut Media) -> Self {
        Self {
            duration: m.duration(),
            tracks: m.audio_tracks(),
            captions: m.subtitle_tracks().to_vec(),
            languages: m.languages().to_vec(),
            chapters: m.chapters().to_vec(),
            fonts: m.take_fonts(),
            missing: m.missing().to_vec(),
            notice: m.notice().map(String::from),
            details: crate::details(path, Some(m)),
        }
    }
}

/// Open all of a file on another thread until `stop` is set.
pub(crate) fn rest(
    path: PathBuf,
    stop: Arc<AtomicBool>,
    notify: impl FnOnce() + Send + 'static,
    open: impl FnOnce() -> Result<Media, String> + Send + 'static,
) -> Option<(Receiver<Box<Media>>, Receiver<Facts>)> {
    let (send, whole) = mpsc::channel();
    let (tell, facts) = mpsc::channel();
    let work = move || {
        let done = index::interruptible(stop, || {
            let mut m = open()?;
            let facts = Facts::from_media(&path, &mut m);
            Ok((facts, m))
        });
        if let Ok((facts, m)) = done {
            let _ = send.send(Box::new(m));
            let _ = tell.send(facts);
        }
        drop(tell);
        notify();
    };
    let thread = std::thread::Builder::new().name("bear-index".into());
    thread.stack_size(8 << 20).spawn(work).ok()?;
    Some((whole, facts))
}

#[test]
fn index_completion_publishes_before_waking_even_on_failure() {
    let (send, done) = mpsc::channel();
    let (_, facts) = rest(
        PathBuf::new(),
        Arc::default(),
        move || send.send(()).unwrap(),
        || Err("cancelled".into()),
    )
    .unwrap();
    done.recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(matches!(facts.try_recv(), Err(TryRecvError::Disconnected)));
}
