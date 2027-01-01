//! Remember normal window geometry separately from media and private history.
use super::*;
use look::tokens::{SIDE, SPLITTER};
use sdl2::{event::WindowEvent, mouse::MouseButton, video::WindowPos};
use serde_json::{from_str, to_string};
use std::io::ErrorKind::NotFound;

#[cfg(windows)]
pub(super) fn hwnd(window: &sdl2::video::Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // SDL's dummy driver has no window manager to query.
    if window.subsystem().current_video_driver() != "windows" {
        return None;
    }
    let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(handle.hwnd.get() as *mut _)
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    position: (i32, i32),
    size: (u32, u32),
    side: i32,
    layout: usize,
    collapsed: bool,
    details: bool,
}

#[derive(Default)]
pub(super) struct Placement {
    width: Option<i32>,
    pub(super) grip: Option<Rect>,
    pub(super) moving: bool,
    normal: Option<Snapshot>,
    protected: bool,
}

fn width(wanted: i32, available: i32) -> i32 {
    wanted.clamp(250, (available - 340 - SPLITTER).max(250))
}

impl Placement {
    pub(super) fn panel(&self, available: i32) -> i32 {
        width(self.width.unwrap_or(SIDE), available)
    }

    pub(super) fn handle(&mut self, event: &Event, available: i32) -> bool {
        match *event {
            Event::MouseButtonDown {
                mouse_btn: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let at = (x, y);
                self.moving = self.grip.is_some_and(|r| r.contains_point(at));
                self.moving
            }
            Event::MouseMotion { x, mousestate, .. } if self.moving => {
                if mousestate.left() {
                    let target = available - x - SPLITTER / 2;
                    self.width = Some(width(target, available));
                } else {
                    self.moving = false;
                }
                true
            }
            Event::MouseButtonUp { .. } => std::mem::take(&mut self.moving),
            _ => false,
        }
    }
}

fn restored(s: Snapshot, screens: &[Rect]) -> Option<Rect> {
    let saved = Rect::new(s.position.0, s.position.1, s.size.0, s.size.1);
    let room = screens
        .iter()
        .find(|r| r.contains_point(saved.center()))
        .or_else(|| screens.first())?;
    let w = s.size.0.max(860).min(room.width());
    let h = s
        .size
        .1
        .max(480)
        .min(room.height().saturating_sub(40).max(1));
    let left = s.position.0.clamp(room.x(), room.right() - w as i32);
    let max_y = room.bottom() - h as i32;
    let top = s.position.1.clamp((room.y() + 40).min(max_y), max_y);
    Some(Rect::new(left, top, w, h))
}

impl Player {
    fn layout_file(&self) -> Option<PathBuf> {
        let file = self.ui.history.file.as_ref()?;
        Some(file.with_file_name("window.json"))
    }

    pub(super) fn restore_layout(&mut self, c: &mut WindowCanvas) {
        let Some(file) = self.layout_file() else {
            return;
        };
        let meta = fs::symlink_metadata(&file);
        if matches!(meta, Err(e) if e.kind() == NotFound) {
            return;
        }
        let text = read_text(&file, 4096).ok();
        let parsed = text.and_then(|s| from_str::<Snapshot>(&s).ok());
        let layouts = [Layout::Split, Layout::Cinema, Layout::Compact];
        let Some(saved) = parsed.filter(|s| s.layout < layouts.len()) else {
            self.ui.placement.protected = true;
            self.msg = "Repair window.json and restart.".into();
            return;
        };
        self.apply_window(c, saved);
        self.ui.layout = layouts[saved.layout];
    }

    fn apply_window(&mut self, c: &mut WindowCanvas, saved: Snapshot) {
        let video = c.window().subsystem();
        let screens = (0..video.num_video_displays().unwrap_or(0))
            .filter_map(|i| video.display_usable_bounds(i).ok())
            .collect::<Vec<_>>();
        if let Some(r) = restored(saved, &screens) {
            let pos = WindowPos::Positioned;
            let _ = c.window_mut().set_size(r.width(), r.height());
            c.window_mut().set_position(pos(r.x()), pos(r.y()));
        }
        self.ui.placement.width = Some(saved.side);
        self.ui.collapsed = saved.collapsed;
        self.ui.facts = saved.details;
        self.ui.placement.normal = Some(saved);
    }

    pub(super) fn remember_layout(&mut self, c: &WindowCanvas) {
        let window = c.window();
        let normal = !window.is_minimized() && !window.is_maximized();
        if self.ui.full || self.ui.pip.is_some() || !normal {
            return;
        }
        self.ui.placement.normal = Some(Snapshot {
            position: window.position(),
            size: window.size(),
            side: self.ui.placement.width.unwrap_or(SIDE),
            layout: self.ui.layout as usize,
            collapsed: self.ui.collapsed,
            details: self.ui.facts,
        });
    }

    pub(super) fn save_layout(&mut self) {
        let Some(path) = self.layout_file() else {
            return;
        };
        let Some(state) = self.ui.placement.normal else {
            return;
        };
        if self.ui.placement.protected {
            return;
        }
        let save = move || -> Result<(), String> {
            let json = to_string(&state).map_err(|e| e.to_string())?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            files::atomic(&path, &json).map_err(|e| e.to_string())
        };
        let result = self.schedule(storage::Kind::Save, save, |p, saved| {
            if let Err(e) = saved {
                p.msg = format!("Window layout not saved · {e}");
            }
        });
        if let Err(e) = result {
            self.msg = e;
        }
    }

    pub(super) fn window_input(&mut self, e: &Event, w: i32) -> Option<Action> {
        let ui = &mut self.ui;
        if ui.menu.is_some() || ui.full {
            ui.placement.moving = false;
            return None;
        }
        if let Event::Window {
            win_event: WindowEvent::FocusLost,
            ..
        } = e
        {
            ui.placement.moving = false;
            return None;
        }
        if let Event::MouseButtonDown {
            mouse_btn: MouseButton::Middle,
            x,
            y,
            ..
        } = *e
        {
            return match self.hit(x, y) {
                Some(Action::Tab(Some(i))) => Some(Action::CloseTab(i)),
                hit @ Some(Action::CloseTab(_)) => hit,
                _ => None,
            };
        }
        ui.placement.handle(e, w).then_some(Action::Keep)
    }
}

#[test]
fn narrow_layout_leaves_room_for_the_film_and_preserves_the_preference() {
    let mut p = Placement::default();
    assert_eq!(p.panel(860), 300);
    p.width = Some(750);
    assert_eq!(p.panel(860), 516);
    assert_eq!(p.panel(1920), 750);
    assert_eq!(width(-15, 860), 250);
}

#[test]
fn unplugging_the_second_display_keeps_the_title_and_buttons_reachable() {
    let state = Snapshot {
        position: (1560, 140),
        size: (1160, 720),
        side: 330,
        layout: 1,
        collapsed: true,
        details: false,
    };
    let first = Rect::new(0, 0, 1024, 620);
    let second = Rect::new(1024, 0, 1920, 1080);
    let r = restored(state, &[first]).unwrap();
    assert!(first.contains_rect(r));
    assert_eq!(r.y(), 40);
    let r = restored(state, &[first, second]).unwrap();
    assert_eq!((r.x(), r.y()), state.position);
    assert_eq!(r.size(), state.size);
    assert!(restored(state, &[]).is_none());
}
