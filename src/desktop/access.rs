//! Deliver platform accessibility requests on the SDL event thread.

use super::*;
use accesskit::{Action as Request, ActionData, ActionHandler, ActionRequest};
use accesskit::{ActivationHandler, NodeId, TreeUpdate};
use dials::Dial;
use manual::Target;
use preferences::Change;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, SyncSender, sync_channel},
};

mod tree;
pub(super) use tree::Labels;

#[cfg(target_os = "linux")]
type Adapter = accesskit_unix::Adapter;
#[cfg(windows)]
type Adapter = accesskit_windows::SubclassingAdapter;

#[derive(Clone, Default)]
struct Listening(Arc<AtomicBool>);

impl ActivationHandler for Listening {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.store(true, Ordering::Release);
        crate::wake::changed();
        None
    }
}

#[cfg(any(test, target_os = "linux"))]
impl accesskit::DeactivationHandler for Listening {
    fn deactivate_accessibility(&mut self) {
        self.0.store(false, Ordering::Release);
        crate::wake::changed();
    }
}

struct SendRequest(SyncSender<ActionRequest>);

impl ActionHandler for SendRequest {
    fn do_action(&mut self, request: ActionRequest) {
        if self.0.try_send(request).is_ok() {
            crate::wake::changed();
        }
    }
}

/// Drop the adapter before SDL destroys its window.
pub(super) struct Bridge {
    #[cfg(any(target_os = "linux", windows))]
    adapter: Option<Adapter>,
    requests: Receiver<ActionRequest>,
    listening: Listening,
    targets: Vec<(NodeId, usize)>,
}

impl Bridge {
    pub fn new(c: &mut WindowCanvas) -> Self {
        let (tx, requests) = sync_channel(64);
        let listening = Listening::default();
        let handler = SendRequest(tx);
        let video = c.window().subsystem().current_video_driver();
        #[cfg(target_os = "linux")]
        let adapter = if video == "dummy" {
            None
        } else {
            let on = listening.clone();
            Some(Adapter::new(on, handler, listening.clone()))
        };
        #[cfg(windows)]
        let adapter = platform(c, video, listening.clone(), handler);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = (handler, video);
        Self {
            #[cfg(any(windows, target_os = "linux"))]
            adapter,
            requests,
            listening,
            targets: vec![],
        }
    }

    #[cfg(test)]
    pub fn request_tree(&mut self) {
        assert!(self.listening.request_initial_tree().is_none());
    }

    #[cfg(test)]
    pub fn deactivate_tree(&mut self) {
        accesskit::DeactivationHandler::deactivate_accessibility(&mut self.listening);
    }

    pub fn begin(&mut self, p: &mut Player) {
        p.ui.labels.enabled = self.listening.0.load(Ordering::Acquire);
    }

    pub fn publish(&mut self, c: &mut WindowCanvas, p: &mut Player) {
        if !p.ui.labels.enabled {
            return;
        }
        self.targets.clear();
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(native) = self.adapter.as_mut() {
            #[cfg(target_os = "linux")]
            update_window(c, native);
            let update = || tree::build(p, &mut self.targets);
            #[cfg(target_os = "linux")]
            native.update_if_active(update);
            #[cfg(windows)]
            if let Some(events) = native.update_if_active(update) {
                events.raise();
            }
        }
        self.dispatch_request(c, p);
    }
    fn dispatch_request(&mut self, c: &mut WindowCanvas, p: &mut Player) {
        while let Ok(request) = self.requests.try_recv() {
            let id = request.target_node;
            let hit = self.targets.iter().find(|v| v.0 == id);
            let Some((_, index)) = hit else {
                continue;
            };
            if let Err(e) = deliver(p, c, *index, request) {
                p.msg = e;
            }
            // Rebuild targets before accepting another queued command. A
            // burst of requests can share a single wake, so rearm it here.
            crate::wake::changed();
            break;
        }
    }
}

#[cfg(windows)]
fn platform(
    c: &mut WindowCanvas,
    driver: &str,
    on: Listening,
    send: SendRequest,
) -> Option<Adapter> {
    if driver != "windows" {
        return None;
    }
    let adapter =
        window::hwnd(c.window()).map(|hwnd| Adapter::new(accesskit_windows::HWND(hwnd), on, send));
    c.window_mut().show();
    adapter
}

#[cfg(target_os = "linux")]
fn update_window(c: &WindowCanvas, adapter: &mut Adapter) {
    let (x, y) = c.window().position();
    let (w, h) = c.window().size();
    let bounds = accesskit::Rect::new(
        x.into(),
        y.into(),
        f64::from(x) + f64::from(w),
        f64::from(y) + f64::from(h),
    );
    adapter.set_root_window_bounds(bounds, bounds);
    adapter.update_window_focus_state(c.window().has_input_focus());
}

fn deliver(
    p: &mut Player,
    c: &mut WindowCanvas,
    index: usize,
    r: ActionRequest,
) -> Result<(), String> {
    let Some(&(_, a)) = p.ui.buttons.get(index) else {
        return Ok(());
    };
    if r.target_tree != accesskit::TreeId::ROOT {
        return Ok(());
    }
    match r.action {
        Request::Focus => focus(p, index, a),
        Request::Click if tree::clickable(a) => p.action(a, c)?,
        Request::Increment => adjust(p, a, 1.),
        Request::Decrement => adjust(p, a, -1.),
        Request::SetValue => set(p, a, r.data),
        _ => (),
    }
    Ok(())
}

fn focus(p: &mut Player, i: usize, a: Action) {
    p.ui.set_cursor(Some(i));
    p.ui.rows.active = false;
    match a {
        Action::Manual(target @ (Target::Search | Target::Article | Target::Topic(_))) => {
            p.ui.manual.select(target);
        }
        Action::Preference(Change::Search) => p.ui.preferences.searching = true,
        Action::Edit(edit) => {
            p.ui.set_cursor(None);
            p.ui.sub.focus_control(edit);
        }
        Action::RunCommand(index) => command_focus(&mut p.ui, index),
        Action::Track(row) => {
            p.ui.rows.active = true;
            p.ui.rows.cursor = Some(row);
        }
        Action::Slide(d) => p.ui.focus = Some(d),
        Action::Interval => p.ui.focus = Some(Dial::Interval),
        Action::Line => p.ui.focus = Some(Dial::Band(p.band())),
        _ => p.ui.focus = None,
    }
}

fn command_focus(ui: &mut Desktop, index: usize) {
    ui.focus_command(index);
    let field = ui
        .buttons
        .iter()
        .position(|(_, a)| matches!(a, Action::Field));
    ui.set_cursor(field);
}

fn adjust(p: &mut Player, a: Action, step: f64) {
    if let Some((now, _, _, by)) = tree::range(p, a) {
        set(p, a, Some(ActionData::NumericValue(now + by * step)));
    }
}

fn replace(p: &mut Player, a: Action, s: &str) {
    if s.len() > 8192 || s.chars().any(char::is_control) {
        return;
    }
    match a {
        Action::Field => p.ui.replace_field(s),
        Action::Manual(Target::Search) => p.ui.manual.edit(s, true),
        Action::Preference(Change::Search) if s.len() < 160 => {
            p.ui.preferences.searching = true;
            p.ui.preferences.query.clear();
            p.preference_text(s);
        }
        _ => (),
    }
}

fn set(p: &mut Player, a: Action, data: Option<ActionData>) {
    if let Some(ActionData::Value(s)) = &data {
        replace(p, a, s);
        return;
    }
    let Some(ActionData::NumericValue(v)) = data else {
        return;
    };
    let Some((_, low, high, _)) = tree::range(p, a) else {
        return;
    };
    if !v.is_finite() {
        return;
    }
    let value = v.clamp(low, high);
    match a {
        Action::Volume => p.volume = (value / 100.) as f32,
        Action::Seek => p.seek(value),
        Action::Interval => p.set_interval(value.round() as usize),
        Action::Slide(d) => p.turn(d, value.round() as i32),
        Action::Line => p.turn(Dial::Band(p.band()), value.round() as i32),
        _ => (),
    }
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    use accesskit::Role;
    p.ui.labels.enabled = true;
    view::draw(c, f, p).unwrap();
    let mut targets = vec![];
    let tree = tree::build(p, &mut targets);
    for (_, n) in &tree.nodes {
        if n.role() == Role::Slider {
            assert!(n.label().is_some());
        }
    }
    assert!(tree.nodes.iter().any(|(_, n)| n.role() == Role::Status));
    let saved = p.volume;
    p.volume = 0.4;
    adjust(p, Action::Volume, 1.);
    assert_eq!(p.volume, 0.45);
    set(p, Action::Volume, Some(ActionData::NumericValue(f64::NAN)));
    assert_eq!(p.volume, 0.45);
    p.volume = saved;
    check_dialog(p, c, f);
    check_help(p, c, f);
    check_commands(p, c, f);
    p.ui.labels.enabled = false;
}

#[cfg(test)]
fn check_dialog(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    use accesskit::Role;
    p.action(Action::Menu(Menu::Network), c).unwrap();
    view::draw(c, f, p).unwrap();
    let mut targets = vec![];
    let tree = tree::build(p, &mut targets);
    assert!(tree.nodes.iter().any(|(_, n)| n.is_modal()));
    for (id, node) in &tree.nodes {
        assert!(!matches!(node.role(), Role::Slider | Role::ListItem));
        if node.role() == Role::TextInput {
            assert_eq!(*id, tree.focus);
            assert_eq!(node.value(), Some(p.ui.field_value()));
            assert!(node.supports_action(Request::SetValue));
        }
    }
    assert!(tree.nodes.iter().any(|(_, n)| n.role() == Role::TextInput));
    let saved = p.ui.url.clone();
    let value = ActionData::Value("été".into());
    set(p, Action::Field, Some(value));
    assert_eq!(p.ui.url, "été");
    p.ui.url = saved;
    p.action(Action::Hide, c).unwrap();
}

#[cfg(test)]
fn check_help(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    use accesskit::Role;
    let initial = std::mem::take(&mut p.ui.manual);
    p.action(Action::Menu(Menu::Guide), c).unwrap();
    view::draw(c, f, p).unwrap();
    let mut targets = vec![];
    let tree = tree::build(p, &mut targets);
    let search = tree.nodes.iter().find(|v| v.0 == tree.focus).unwrap();
    assert_eq!(search.1.role(), Role::TextInput);
    assert_eq!(search.1.label(), Some("Search help"));
    assert!(tree.nodes.iter().any(|v| v.1.role() == Role::ListItem));
    let topic = Action::Manual(Target::Topic(1));
    let i =
        p.ui.buttons
            .iter()
            .position(|b| matches!(b.1, Action::Manual(Target::Topic(1))));
    focus(p, i.unwrap(), topic);
    view::draw(c, f, p).unwrap();
    assert_eq!(p.ui.manual.selected, 1);
    assert!(p.ui.manual.focus == manual::Focus::Topics);
    let target = Action::Manual(Target::Search);
    replace(p, target, "all keys");
    assert_eq!(p.ui.manual.query, "all keys");
    assert!(!p.ui.manual.topics.is_empty());
    replace(p, target, "forbidden\n");
    assert_eq!(p.ui.manual.query, "all keys");
    p.action(Action::Manual(Target::Close), c).unwrap();
    p.ui.manual = initial;
}

#[cfg(test)]
pub(super) fn gallery_selection(p: &Player, expected: &str) {
    use accesskit::Role;
    let mut targets = vec![];
    let tree = tree::build(p, &mut targets);
    let selected = tree.nodes.iter().find(|v| v.0 == tree.focus).unwrap();
    let node = &selected.1;
    assert_eq!(node.role(), Role::ListItem);
    assert_eq!(node.label(), Some(expected));
    assert_eq!(node.is_selected(), Some(true));
    assert!(node.supports_action(Request::Click));
}

#[cfg(test)]
pub(super) fn caption_option(p: &Player, index: usize) {
    use accesskit::{Role, Toggled};
    let mut targets = vec![];
    let tree = tree::build(p, &mut targets);
    let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
    assert_eq!(node.role(), Role::RadioButton);
    let name = format!("{index} · Embedded font {index}");
    assert_eq!(node.label(), Some(name.as_str()));
    assert_eq!(node.toggled(), Some(Toggled::True));
    assert!(node.supports_action(Request::Click));
}

#[cfg(test)]
fn check_commands(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    p.action(Action::Menu(Menu::Commands), c).unwrap();
    view::draw(c, f, p).unwrap();
    let field = p.ui.active_index().unwrap();
    let area = p.ui.buttons[field].0.center();
    assert!(p.focus_key(K::Tab, false).is_some());
    assert!(matches!(p.ui.focused_control(), Some((_, Action::Hide))));
    assert!(p.focus_key(K::Tab, false).is_some());
    assert_eq!(p.ui.active_index(), Some(field));
    p.ui.pointer_focus(area.x, area.y);
    assert_eq!(p.ui.active_index(), Some(field));
    let first = active_command(p);
    let mut actions = p.ui.buttons.iter().enumerate();
    let (i, &(_, a)) = actions
        .find(|(_, b)| matches!(b.1, Action::RunCommand(1)))
        .unwrap();
    focus(p, i, a);
    view::draw(c, f, p).unwrap();
    assert_eq!(p.ui.active_index(), Some(field));
    assert_ne!(active_command(p), first);
    replace(p, Action::Field, "no command with this title");
    view::draw(c, f, p).unwrap();
    let update = tree::build(p, &mut vec![]);
    let (_, input) = update.nodes.iter().find(|v| v.0 == update.focus).unwrap();
    assert_eq!(input.active_descendant(), None);
    assert!(input.owns().is_empty());
    p.action(Action::Hide, c).unwrap();
}

#[cfg(test)]
fn active_command(p: &Player) -> NodeId {
    use accesskit::Role;
    let update = tree::build(p, &mut vec![]);
    let (_, field) = update.nodes.iter().find(|v| v.0 == update.focus).unwrap();
    assert_eq!(field.role(), Role::TextInput);
    assert_eq!(field.label(), Some("Search commands"));
    let active = field.active_descendant().unwrap();
    assert!(field.owns().contains(&active));
    let (_, item) = update.nodes.iter().find(|v| v.0 == active).unwrap();
    let cursor = p.ui.commands.cursor.unwrap();
    let row = &p.ui.commands.results[cursor];
    assert_eq!(item.role(), Role::ListItem);
    assert_eq!(item.label(), Some(row.name.as_str()));
    assert_eq!(item.keyboard_shortcut(), Some(row.shortcut.as_str()));
    assert!(item.supports_action(Request::Click));
    active
}
