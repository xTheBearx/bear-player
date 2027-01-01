// Exercise repair transitions without relying on a decoder or live files.
use super::*;
use bear_player::RepairConfidence;
use std::sync::mpsc::Sender;

fn fake_job(mode: Mode) -> (Job, Sender<Answer>) {
    let (tx, result) = mpsc::channel();
    let job = Job {
        result,
        damaged: "first.mp4".into(),
        mode,
        progress: Arc::default(),
        cancel: Arc::default(),
    };
    (job, tx)
}

fn paths() -> Vec<PathBuf> {
    ["first.mp4", "last.mp4"].map(PathBuf::from).to_vec()
}

fn saved() -> RepairResult {
    RepairResult {
        path: "restored.mp4".into(),
        selected: Some(RepairDepth::Twelve),
        confidence: RepairConfidence::Verified,
        evidence: "Sequence header".into(),
        ..RepairResult::default()
    }
}

#[test]
fn batch_snapshots_local_files_once_in_order() {
    let mut queue = paths();
    queue.insert(0, "https://example.com/movie.mp4".into());
    queue.push("first.mp4".into());
    queue.push("rtsp://example.com/video".into());
    let plan = Plan::new(45, &queue);
    queue.clear();
    assert_eq!(plan.files, paths());
    assert_eq!(plan.skipped, 3);
    assert_eq!(plan.id, 45);
}

#[test]
fn failure_advances_and_does_not_replace_a_later_report() {
    let mut batch = Activity::new(3, paths(), true);
    assert_eq!(batch.progress("Scanning"), "1 of 2 · Scanning");
    assert_eq!(batch.next().unwrap(), paths()[0]);
    batch.failed("Damaged".into());
    assert_eq!(batch.progress("Saving"), "2 of 2 · Saving");
    assert_eq!(batch.next().unwrap(), paths()[1]);
    batch.saved(&saved());
    assert!(batch.next().is_none());
    assert_eq!(batch.finished[0].report, "Damaged");
    let last = &batch.finished[1];
    assert!(last.title.contains("Verified"));
    assert!(last.report.contains("12-bit"));
    assert!(last.report.contains("Sequence header"));
    assert!(last.report.contains("restored.mp4"));
    assert!(batch.summary().contains("1 of 2"));
}

#[test]
fn confidence_only_labels_identified_video() {
    let normal = RepairResult {
        text: "Restored audio".into(),
        ..RepairResult::default()
    };
    assert_eq!(activity::message(&normal), "Restored audio");
    assert!(activity::message(&saved()).starts_with("Verified"));
}

#[test]
fn stale_buttons_cannot_confirm_a_forced_repair_or_batch() {
    let force = Choice::Start(RepairDepth::ForceTen, 7);
    assert!(!force.shown(None));
    assert!(!force.shown(Some(Menu::Hevc(Prompt::Advanced(6)))));
    assert!(!force.shown(Some(Menu::Hevc(Prompt::Choose(7)))));
    assert!(force.shown(Some(Menu::Hevc(Prompt::Advanced(7)))));
    let batch = Choice::BeginBatch(17);
    assert!(!batch.shown(Some(Menu::Hevc(Prompt::Batch(18)))));
    assert!(batch.shown(Some(Menu::Hevc(Prompt::Batch(17)))));
}

fn image() -> Outcome {
    Outcome::Preview(RepairPreview {
        width: 8,
        height: 4,
        eight: vec![60; 96],
        ten: vec![180; 96],
    })
}

fn preview(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let generation = p.ui.generation;
    let (job, tx) = fake_job(Mode::Preview(generation, false));
    p.ui.mend.job = Some(job);
    p.ui.menu = Some(Menu::Hevc(Prompt::Activity(0)));
    tx.send(Ok(image())).unwrap();
    p.update_mend();
    assert!(matches!(p.ui.menu, Some(Menu::Hevc(Prompt::Preview(_)))));
    view::draw(c, f, p).unwrap();
    let mut found = vec![];
    for (r, action) in &p.ui.buttons {
        if let Action::Repair(Choice::Start(d, id)) = action {
            let hit = p.hit(r.center().x, r.center().y);
            assert!(matches!(hit, Some(Action::Repair(_))));
            assert_eq!(*id, generation);
            found.push(*d);
        }
    }
    assert_eq!(found, [Eight, RepairDepth::Both, Ten]);
    p.action(Action::Hide, c).unwrap();
    p.ui.mend.ready = None;
    let (old, tx) = fake_job(Mode::Preview(generation.wrapping_sub(1), false));
    p.ui.mend.job = Some(old);
    tx.send(Ok(image())).unwrap();
    p.update_mend();
    assert!(p.ui.menu.is_none() && p.ui.mend.ready.is_none());
}

fn cancel(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let (job, tx) = fake_job(Mode::Batch);
    let flag = job.cancel.clone();
    *job.progress.lock().unwrap() = Some("Looking for pictures".into());
    p.ui.mend.serial = 7;
    p.ui.mend.job = Some(job);
    p.ui.mend.activity = Activity::new(7, paths(), true);
    p.update_mend();
    assert!(p.ui.mend.status.starts_with("1 of 2"));
    p.mend(Choice::Cancel(6));
    assert!(!flag.load(Ordering::Relaxed));
    p.mend(Choice::Cancel(7));
    assert!(flag.load(Ordering::Relaxed));
    // The current copy may have been published just before cancellation.
    tx.send(Ok(Outcome::Saved(Box::new(saved())))).unwrap();
    p.update_mend();
    assert!(!p.ui.mend.busy());
    assert!(p.ui.mend.activity.next().is_none());
    assert_eq!(p.ui.mend.activity.finished.len(), 1);
    view::draw(c, f, p).unwrap();
    let report = Menu::Hevc(Prompt::Report(7, 0));
    let mut rows = p.ui.buttons.iter();
    assert!(rows.any(|r| matches!(r.1, Action::Menu(m) if m == report)));
    p.action(Action::Menu(report), c).unwrap();
    view::draw(c, f, p).unwrap();
    p.action(Action::Hide, c).unwrap();
}

fn worker_failures(p: &mut Player, c: &mut WindowCanvas) {
    let folder = tempfile::tempdir().unwrap();
    let paths = paths().iter().map(|p| folder.path().join(p)).collect();
    let queue = std::mem::replace(&mut p.list, paths);
    p.ui.menu = Some(Menu::Files);
    p.action(Action::Repair(Choice::PlanBatch), c).unwrap();
    p.list = queue;
    let id = p.ui.mend.serial;
    let begin = Action::Repair(Choice::BeginBatch(id));
    p.action(begin, c).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while p.ui.mend.busy() {
        assert!(Instant::now() < until);
        p.update_mend();
        std::thread::sleep(Duration::from_millis(1));
    }
    let results = &p.ui.mend.activity.finished;
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r.title == "Failed"));
    assert!(p.ui.mend.status.contains("0 of 2"));
    p.action(Action::Hide, c).unwrap();
}

pub(in crate::desktop) fn run(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let before = (p.list.clone(), p.idx);
    let msg = std::mem::take(&mut p.msg);
    preview(p, c, f);
    cancel(p, c, f);
    batch_scrolling(p, c, f);
    worker_failures(p, c);
    assert_eq!((&p.list, p.idx), (&before.0, before.1));
    p.ui.mend = Mend::default();
    p.msg = msg;
}

fn batch_actions(p: &Player) -> (Rect, Rect) {
    let mut buttons = p.ui.buttons.iter().rev();
    let start = buttons.find(|b| matches!(b.1, Action::Repair(Choice::BeginBatch(71))));
    let start = start.expect("start batch button").0;
    let cancel = buttons
        .find(|b| matches!(b.1, Action::Hide))
        .expect("cancel button")
        .0;
    assert!(matches!(
        p.hit(start.x() + 3, start.center().y),
        Some(Action::Repair(Choice::BeginBatch(71)))
    ));
    assert!(matches!(
        p.hit(cancel.right() - 2, cancel.center().y),
        Some(Action::Hide)
    ));
    assert!(p.ui.beside.areas.unwrap().0.bottom() < start.y());
    (start, cancel)
}

fn batch_scrolling(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let files = (0..10000)
        .map(|i| PathBuf::from(format!("clip-{i}.mov")))
        .collect();
    p.ui.mend.plan = Some(Plan {
        id: 71,
        files,
        skipped: 0,
    });
    let menu = Menu::Hevc(Prompt::Batch(71));
    p.action(Action::Menu(menu), c).unwrap();
    view::draw(c, f, p).unwrap();
    let buttons = batch_actions(p);
    assert!(p.ui.long);
    for key in [K::PageDown, K::PageUp] {
        let page = p.menu_key(key).expect("dialog paging");
        p.action(page, c).unwrap();
        view::draw(c, f, p).unwrap();
        assert_eq!(p.ui.page > 0, key == K::PageDown);
        assert_eq!(batch_actions(p), buttons);
    }
    assert!(p.wheel(-20000, false).is_none());
    view::draw(c, f, p).unwrap();
    assert!(p.ui.page > 9900);
    assert_eq!(batch_actions(p), buttons);
    p.click_test_control(c, buttons.1);
    assert!(p.ui.menu.is_none() && !p.ui.mend.busy());
    p.ui.mend.plan = None;
}
