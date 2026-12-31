//! Deliver platform accessibility requests on the SDL event thread.

use super::*;
use accesskit::{
    Action as Request, ActionData, ActionHandler, ActionRequest, ActivationHandler, NodeId,
    TreeUpdate,
};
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
        None
    }
}

#[cfg(target_os = "linux")]
impl accesskit::DeactivationHandler for Listening {
    fn deactivate_accessibility(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct SendRequest(SyncSender<ActionRequest>);

impl ActionHandler for SendRequest {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self.0.try_send(request);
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
        let adapter =
            (video != "dummy").then(|| Adapter::new(listening.clone(), handler, listening.clone()));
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
        while let Ok(request) = self.requests.try_recv() {
            let id = request.target_node;
            let Some((_, index)) = self.targets.iter().find(|v| v.0 == id) else {
                continue;
            };
            if let Err(e) = deliver(p, c, *index, request) {
                p.msg = e;
            }
            // A command can change the list or modal surface.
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
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if driver != "windows" {
        return None;
    }
    let adapter = c.window().window_handle().ok().and_then(|w| {
        let RawWindowHandle::Win32(handle) = w.as_raw() else {
            return None;
        };
        let hwnd = accesskit_windows::HWND(handle.hwnd.get() as *mut _);
        Some(Adapter::new(hwnd, on, send))
    });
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
        Request::Focus => p.ui.set_cursor(Some(index)),
        Request::Click
            if !matches!(a, Action::Field | Action::Seek) && tree::range(p, a).is_none() =>
        {
            p.action(a, c)?
        }
        Request::Increment => adjust(p, a, 1.),
        Request::Decrement => adjust(p, a, -1.),
        Request::SetValue => set(p, a, r.data),
        _ => (),
    }
    Ok(())
}

fn adjust(p: &mut Player, a: Action, step: f64) {
    if let Some((now, _, _, by)) = tree::range(p, a) {
        set(p, a, Some(ActionData::NumericValue(now + by * step)));
    }
}

fn set(p: &mut Player, a: Action, data: Option<ActionData>) {
    if let (Action::Field, Some(ActionData::Value(s))) = (a, &data) {
        p.ui.replace_field(s);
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
        Action::Line => p.turn(dials::Dial::Band(p.band()), value.round() as i32),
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
