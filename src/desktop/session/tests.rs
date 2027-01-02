//! Recover without applying stale results, crossing windows or leaking URLs.
use super::*;

fn begin(path: &Path) -> Session {
    let mut session = Session {
        worker: Some(Worker::start(path.to_owned()).unwrap()),
        waiting: true,
        ..Session::default()
    };
    settle(&mut session);
    session
}

fn settle(session: &mut Session) -> Option<String> {
    let start = Instant::now();
    while session.waiting || session.writing {
        if let Some(message) = session.poll() {
            return Some(message);
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn send(session: &mut Session, request: Request) {
    session.submit(request).unwrap();
    assert_eq!(settle(session), None);
}

fn end(mut session: Session, clean: bool) {
    let worker = session.worker.take().unwrap();
    if clean {
        worker.send.send(Request::Close).unwrap();
    }
    drop(worker.send);
    worker.handle.join().unwrap();
}

fn interrupt(path: &Path, queue: &[PathBuf]) {
    let mut session = begin(path);
    send(&mut session, Request::Enable);
    let snapshot = Snapshot::capture(queue, 1, 4.25);
    send(&mut session, Request::Save(snapshot));
    end(session, false);
}

#[test]
fn one_wake_consumes_the_checkpoint_and_disable_replies() {
    let (send, _requests) = std::sync::mpsc::channel();
    let (writer, replies) = std::sync::mpsc::channel();
    let worker = Worker {
        send,
        replies,
        handle: std::thread::spawn(|| ()),
    };
    let mut session = Session {
        worker: Some(worker),
        state: State::On,
        ..Default::default()
    };
    assert_eq!(session.deadline(), Some(Duration::ZERO));
    session.submit(Request::Save(None)).unwrap();
    assert_eq!(session.deadline(), None);
    session.submit(Request::Disable).unwrap();
    writer.send(Reply::Saved(Ok(()))).unwrap();
    writer.send(Reply::Ready(Ok(State::Off))).unwrap();
    assert_eq!(session.poll(), None);
    assert!(!session.writing && !session.waiting && !session.enabled());
    assert_eq!(session.deadline(), None);
    end(session, false);
}

#[test]
fn opt_in_crash_and_clean_exit_are_distinct() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("recovery.json");
    let session = begin(&path);
    assert!(!session.enabled() && !path.exists());
    end(session, true);
    let files = ["a.mp4", "b.mov"].map(|p| root.path().join(p));
    interrupt(&path, &files);
    let prior = begin(&path);
    assert!(prior.available() && !prior.due());
    end(prior, true);
    let mut again = begin(&path);
    assert!(again.available());
    send(&mut again, Request::Discard);
    assert!(again.due());
    send(&mut again, Request::Save(Snapshot::capture(&files, 0, 9.)));
    end(again, true);
    assert_eq!(fs::read_to_string(&path).unwrap(), "null");
    let mut clean = begin(&path);
    assert!(clean.enabled() && !clean.available());
    send(&mut clean, Request::Disable);
    end(clean, true);
    assert!(!path.exists());
}

#[test]
fn a_second_window_cannot_clear_or_claim_an_active_checkpoint() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("recovery.json");
    let mut first = begin(&path);
    let mut second = begin(&path);
    send(&mut first, Request::Enable);
    let files = [root.path().join("a.y4m")];
    send(&mut first, Request::Save(Snapshot::capture(&files, 0, 1.)));
    second.submit(Request::Enable).unwrap();
    assert!(settle(&mut second).is_some());
    assert!(!second.enabled());
    end(second, true);
    let third = begin(&path);
    assert!(!third.enabled() && !third.available());
    end(third, true);
    end(first, false);
    let mut restored = begin(&path);
    assert!(restored.available());
    send(&mut restored, Request::Disable);
    end(restored, true);
    assert!(!path.exists());
}

#[test]
fn mixed_queues_preserve_the_local_index_and_exclude_addresses() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("recovery.json");
    let files = [
        "https://server/a?secret".into(),
        root.path().join("b.y4m"),
        r"\\server\share\secret".into(),
        "//server/secret".into(),
        "rtp://server/secret".into(),
        root.path().join("a.y4m"),
    ];
    interrupt(&path, &files);
    assert!(!fs::read_to_string(&path).unwrap().contains("secret"));
    let session = begin(&path);
    let State::Interrupted(queue) = &session.state else {
        panic!("No checkpoint");
    };
    assert_eq!(queue.files, [files[1].clone(), files[5].clone()]);
    assert_eq!((queue.index, queue.seconds), (0, 4.25));
    end(session, true);
    let remote = Snapshot::capture(&files, 0, 12.).unwrap().local().unwrap();
    assert_eq!((remote.index, remote.seconds), (0, 0.));
    assert!(
        Snapshot::capture(&files[..1], 0, 9.)
            .unwrap()
            .local()
            .is_none()
    );
}

#[test]
fn malformed_files_cannot_enable_recording_or_reach_playback() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("recovery.json");
    for value in [
        "{",
        r#"{"files":["https://example.org/"],"index":0,"seconds":1}"#,
        r#"{"files":["relative.mov"],"index":0,"seconds":0}"#,
        r#"{"files":[],"index":1,"seconds":-1}"#,
        r#"{"files":["//server/share"],"index":0,"seconds":2}"#,
    ] {
        fs::write(&path, value).unwrap();
        let mut invalid = begin(&path);
        assert!(!invalid.due() && !invalid.available());
        send(&mut invalid, Request::Disable);
        end(invalid, true);
        assert!(!path.exists());
    }
}

#[test]
fn huge_queues_keep_just_the_current_item() {
    let mut files = vec![PathBuf::from("a.mp4"); MAX_ITEMS + 1];
    files[MAX_ITEMS] = "b.mp4".into();
    let queue = Snapshot::capture(&files, MAX_ITEMS, 20.).unwrap();
    assert_eq!(queue.files, [PathBuf::from("b.mp4")]);
    assert_eq!(queue.index, 0);
    assert!(Snapshot::capture(&files, 0, f64::NAN).is_none());
    assert!(Snapshot::capture(&[], 0, 2.).is_none());
}

pub(in crate::desktop) fn exercise(p: &mut Player, dir: &Path) {
    p.session_close();
    let history = p.ui.history.file.take();
    p.session_start(false);
    p.session_toggle();
    assert!(p.ui.session.worker.is_none());
    p.ui.history.file = history;
    let files = ["a.y4m", "b.y4m"].map(|name| dir.join(name));
    let path = dir.join("recovery.json");
    interrupt(&path, &files);
    p.ingest(vec![dir.join("c.y4m")], true);
    p.drain_storage().unwrap();
    p.session_start(true);
    assert_eq!(settle(&mut p.ui.session), None);
    p.session_tick();
    assert_eq!(p.list, [dir.join("c.y4m")]);
    assert!(p.ui.session.available());
    p.session_restore();
    p.wait_ready();
    assert_eq!(p.list, files);
    assert_eq!((p.idx, p.pos), (1, 4.25));
    p.session_restore();
    assert_eq!(p.ui.lib.tabs(p.list.len()).last().unwrap().1, 2);
    p.session_close();
    assert_eq!(fs::read_to_string(&path).unwrap(), "null");
    p.clear();
}
