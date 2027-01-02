//! Bounded, path-free UI heartbeat and retry of unacknowledged worker events.
use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const LIMIT: Duration = Duration::from_secs(3);

struct Beat {
    log: diagnostics::Log,
    at: Instant,
    phase: &'static str,
    actions: VecDeque<&'static str>,
    incident: Option<String>,
    reported: bool,
    sleeping: bool,
    count: usize,
}

impl Default for Beat {
    fn default() -> Self {
        Self {
            log: diagnostics::Log::default(),
            at: Instant::now(),
            phase: "starting",
            actions: VecDeque::new(),
            incident: None,
            reported: false,
            sleeping: false,
            count: 0,
        }
    }
}

impl Beat {
    fn inspect(&mut self, now: Instant) -> Option<String> {
        if self.sleeping || self.reported || now.duration_since(self.at) < LIMIT {
            return None;
        }
        self.log.record("delay", self.phase);
        self.reported = true;
        self.count += 1;
        let labels = self.actions.iter().copied().collect::<Vec<_>>();
        let trace = labels.join(" → ");
        let phase = self.phase;
        let note = format!("UI delayed during {phase} · {trace}");
        self.incident = Some(note.clone());
        Some(note)
    }
}

#[derive(Default)]
pub(crate) struct Health {
    beat: Arc<Mutex<Beat>>,
    open: Option<Instant>,
    seek: Option<Instant>,
    first: Option<u128>,
    jump: Option<u128>,
    resets: usize,
    restarts: usize,
    category: Option<&'static str>,
}

impl Health {
    pub(super) fn observe(&self, path: Option<PathBuf>) {
        self.beat.lock().unwrap().log.start(path);
        let weak = Arc::downgrade(&self.beat);
        let _ = std::thread::Builder::new()
            .name("heartbeat".into())
            .spawn(move || {
                let mut tick = 0;
                loop {
                    std::thread::sleep(Duration::from_millis(500));
                    let Some(beat) = weak.upgrade() else { break };
                    crate::wake::retry_pending();
                    let mut b = beat.lock().unwrap();
                    b.inspect(Instant::now());
                    tick += 1;
                    if tick == 10 {
                        b.log.record("sample", b.phase);
                        tick = 0;
                    }
                }
            });
    }

    pub(crate) fn pulse(&self, phase: &'static str) {
        let mut beat = self.beat.lock().unwrap();
        beat.at = Instant::now();
        beat.phase = phase;
        beat.reported = false;
        beat.sleeping = false;
    }

    pub(crate) fn waiting(&self, timeout: Option<Duration>) {
        let mut beat = self.beat.lock().unwrap();
        beat.phase = "waiting for events";
        beat.at = Instant::now() + timeout.unwrap_or_default();
        beat.reported = false;
        beat.sleeping = timeout.is_none();
    }

    pub(crate) fn action(&self, what: &'static str) {
        let mut beat = self.beat.lock().unwrap();
        if beat.actions.len() == 12 {
            beat.actions.pop_front();
        }
        beat.log.record(what, beat.phase);
        beat.actions.push_back(what);
    }

    pub(crate) fn opening(&mut self) {
        self.open = Some(Instant::now());
        self.first = None;
        self.seek = None;
        self.jump = None;
        self.category = None;
        self.action("open");
    }

    pub(crate) fn seeking(&mut self) {
        self.seek = Some(Instant::now());
        self.action("seek");
    }

    pub(crate) fn ready(&mut self) {
        if let Some(t) = self.open.take() {
            self.first = Some(t.elapsed().as_millis());
        }
        if let Some(t) = self.seek.take() {
            self.jump = Some(t.elapsed().as_millis());
        }
    }

    pub(crate) fn failure(&mut self, error: &str) -> String {
        let group = category(error);
        self.category = Some(group);
        self.action(group);
        format!("{group} · {error}")
    }
}

fn category(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    let has = |text: &str| lower.contains(text);
    let file = ["permission", "not found", "no such file"];
    if has("time limit") || has("timed out") {
        "Timeout"
    } else if file.into_iter().any(has) {
        "File access"
    } else if has("unsupported") || has("not supported") {
        "Unsupported format"
    } else if has("network") || has("connection") {
        "Network"
    } else if has("too large") || has("memory") {
        "Size limit"
    } else {
        "Decoder"
    }
}

impl Player {
    pub(crate) fn restart_decoder(&mut self, error: &engine::Failure) -> bool {
        if !self
            .media
            .as_ref()
            .is_some_and(|m| error.restartable(m.source.live))
        {
            return false;
        }
        let Some(path) = self.list.get(self.idx).cloned() else {
            return false;
        };
        if let Some(at) = self.ui.rescue.retry
            && (self.pos - at).abs() < 10.
        {
            self.playing = false;
            self.media = None;
            self.loader.cancel();
            self.msg = self.ui.health.failure(&error.to_string());
            return true;
        }
        self.ui.rescue.retry = Some(self.pos);
        self.ui.rescue.opening = true;
        self.ui.health.restarts += 1;
        self.ui.health.action("restart");
        self.msg = format!("Restarting decoder at {}", clock(self.pos));
        self.reopen_video(path, self.ui.audio_index);
        true
    }

    pub(super) fn reset_display(&mut self, c: &WindowCanvas) {
        self.ui.health.resets += 1;
        self.ui.health.action("display reset");
        self.let_go();
        self.ui.picture.reset_frame();
        self.ui.detect_renderer(c);
        self.ui.focus = None;
        self.ui.buttons.clear();
    }

    pub(super) fn report(&self) -> Vec<String> {
        let h = &self.ui.health;
        let ms = |v: Option<u128>| v.map_or("—".into(), |n| format!("{n} ms"));
        let beat = h.beat.lock().unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let os = std::env::consts::OS;
        let mut lines = vec![
            format!("Bear Player {version} · {os}"),
            format!("First frame {} · Last seek {}", ms(h.first), ms(h.jump)),
            format!(
                "Display resets {} · Decoder restarts {}",
                h.resets, h.restarts
            ),
            format!("UI delays over 3 s    {}", beat.count),
        ];
        if beat.log.failed() {
            lines.push("Diagnostics log unavailable · Retrying".into());
        }
        lines.push(self.decoder_status());
        if let Some(m) = &self.media {
            report_playback(&mut lines, m);
        }
        if let Some(reason) = h.category {
            lines.push(format!("Last error    {reason}"));
        }
        if let Some(note) = &beat.incident {
            lines.push(note.clone());
        }
        lines
    }

    pub(super) fn export_report(&mut self, c: &WindowCanvas) -> Export {
        let clipboard = c.window().subsystem().clipboard();
        clipboard.set_clipboard_text(&self.report().join("\n"))?;
        self.msg = "Diagnostics copied without file names or addresses".into();
        Ok(())
    }
}

fn report_playback(lines: &mut Vec<String>, m: &Playback) {
    lines.push(format!(
        "{} × {} · {:.2} fps · {:.1} ms decode",
        m.source.w, m.source.h, m.source.fps, m.stats.decode_ms
    ));
    lines.push(format!(
        "Dropped {} · Stalls {}",
        m.stats.dropped, m.stats.stalls
    ));
    #[cfg(windows)]
    if let Some(frame) = &m.output.direct {
        let format = if frame.depth() == 10 { "P010" } else { "NV12" };
        lines.push(format!("Direct3D 11 shared texture · {format}"));
    }
}

#[test]
fn stalled_heartbeat_is_bounded_and_rearms() {
    let h = Health::default();
    for _ in 0..15 {
        h.action("menu");
    }
    h.action("focus lost");
    h.pulse("drawing");
    {
        let mut b = h.beat.lock().unwrap();
        let at = b.at;
        assert!(b.inspect(at).is_none());
        let note = b.inspect(at + LIMIT).unwrap();
        assert!(note.contains("drawing"));
        assert!(note.ends_with("focus lost"));
        assert_eq!(note.matches("menu").count(), 11);
        assert!(b.inspect(at + LIMIT).is_none());
    }
    h.pulse("events");
    let mut b = h.beat.lock().unwrap();
    let at = b.at;
    assert!(b.inspect(at + LIMIT).unwrap().contains("events"));
    assert_eq!(b.count, 2);
}

#[test]
fn intentional_sleep_is_not_a_ui_stall() {
    let h = Health::default();
    h.waiting(None);
    let later = Instant::now() + Duration::from_secs(3600);
    assert!(h.beat.lock().unwrap().inspect(later).is_none());
    h.waiting(Some(Duration::from_secs(30)));
    let mut b = h.beat.lock().unwrap();
    let due = b.at;
    assert!(b.inspect(due).is_none());
    assert!(b.inspect(due + LIMIT).is_some());
    drop(b);
    h.waiting(None);
    h.pulse("drawing");
    assert!(h.beat.lock().unwrap().inspect(later).is_some());
}

#[test]
fn diagnostics_categorize_without_retaining_raw_paths() {
    let mut h = Health::default();
    let path = "/private/secret";
    assert!(
        h.failure(&format!("Permission denied {path}"))
            .contains(path)
    );
    assert_eq!(h.category, Some("File access"));
    assert_eq!(category("The decoder exceeded its time limit"), "Timeout");
    assert_eq!(category("Unsupported stream"), "Unsupported format");
}

type Export = Result<(), String>;
