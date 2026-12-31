//! Describe the controls from the same draw pass that owns pointer events.

use super::*;
use accesskit::{Live, Node, Rect as Bounds, Role, TreeId, TreeInfo};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

#[derive(Default)]
pub(in crate::desktop) struct Labels {
    pub enabled: bool,
    names: HashMap<usize, String>,
    selected: HashSet<usize>,
    checks: HashSet<usize>,
    notes: Vec<(Rect, String)>,
}

impl Labels {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.enabled);
    }

    pub fn mark(&mut self, i: usize, text: &str, selected: bool) {
        if !self.enabled {
            return;
        }
        let name = text.split_once("    ").map_or(text, |v| v.0);
        self.names.insert(i, name.to_owned());
        if selected {
            self.selected.insert(i);
        }
    }

    pub fn check(&mut self, i: usize, text: &str, selected: bool) {
        self.mark(i, text, selected);
        if self.enabled {
            self.checks.insert(i);
        }
    }

    pub fn note(&mut self, r: Rect, text: &str) {
        if self.enabled && !text.trim().is_empty() {
            self.notes.push((r, text.to_owned()));
        }
    }
}

const ROOT: NodeId = NodeId(1);
const STATUS: NodeId = NodeId(2);

fn title(menu: Menu) -> &'static str {
    if let Some(text) = view::dialog_name(menu) {
        return text;
    }
    if let Some((_, text)) = view::TITLES.iter().find(|v| v.0 == menu) {
        return text;
    }
    match menu {
        Menu::Defaults => "Default applications",
        Menu::Preferences(_) => "Preferences",
        Menu::Style => "Caption appearance",
        Menu::Sound => "Sound",
        Menu::Tabs => "Queues",
        Menu::AddTo => "Add to queue",
        Menu::Repeat => "Repeat",
        Menu::Library => "Queue options",
        Menu::Search => "Filter queue",
        _ => "Menu",
    }
}

fn fallback(a: Action) -> &'static str {
    if let Some(label) = keys::command_name(a) {
        return label;
    }
    match a {
        Action::Menu(m) => title(m),
        Action::Volume => "Volume, percent",
        Action::Seek => "Position, seconds",
        Action::Interval => "Image duration",
        Action::Line => "Equalizer",
        Action::CloseTab(_) => "Close queue",
        Action::CancelDecoder(_) => "Cancel",
        Action::Hide => "Close",
        Action::DiscButton(_) => "Disc selection",
        Action::ToggleQueue => "Show or hide queue",
        _ => "Options",
    }
}

fn name(p: &Player, i: usize, a: Action) -> String {
    if let Action::Track(index) = a
        && let Some(file) = p.list.get(index)
    {
        return filename(file);
    }
    p.ui.labels
        .names
        .get(&i)
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| fallback(a).to_owned())
}

// Never reuse a request target after a modal transition or a queue reorder.
// A path (rather than its row number) anchors the queue item's identity.
fn identify(p: &Player, a: Action, text: &str) -> NodeId {
    let mut hash = DefaultHasher::new();
    format!("{:?}", p.ui.menu).hash(&mut hash);
    std::mem::discriminant(&a).hash(&mut hash);
    match a {
        Action::Track(index) => p.list.get(index).hash(&mut hash),
        _ => text.hash(&mut hash),
    }
    NodeId(hash.finish().max(3))
}

fn bounds(r: Rect) -> Bounds {
    let r = zoom::area(r);
    Bounds::new(
        r.x().into(),
        r.y().into(),
        r.right().into(),
        r.bottom().into(),
    )
}

pub(super) fn range(p: &Player, a: Action) -> Option<(f64, f64, f64, f64)> {
    let dial = match a {
        Action::Seek => {
            let end = p.media.as_ref()?.duration();
            return (end > 0. && end.is_finite()).then_some((p.pos, 0., end, 5.));
        }
        Action::Volume => return Some(((p.volume * 100.).into(), 0., (LOUDEST * 100.).into(), 5.)),
        Action::Slide(d) => d,
        Action::Line => dials::Dial::Band(p.band()),
        Action::Interval => dials::Dial::Interval,
        _ => return None,
    };
    let v = p.level(dial);
    Some((v.value.into(), v.low.into(), v.high.into(), v.step.into()))
}

fn slider(p: &Player, a: Action) -> Node {
    let mut node = Node::new(Role::Slider);
    let Some((now, low, high, by)) = range(p, a) else {
        node.set_disabled();
        return node;
    };
    node.set_min_numeric_value(low);
    node.set_max_numeric_value(high);
    node.set_numeric_value(now.clamp(low, high));
    node.set_numeric_value_step(by);
    node.add_action(Request::Decrement);
    node.add_action(Request::Increment);
    node.add_action(Request::SetValue);
    node
}

fn button(p: &Player, i: usize, a: Action) -> Node {
    let checked = p.ui.labels.checks.contains(&i);
    let role = match a {
        Action::Track(_) => Role::ListItem,
        Action::Group(_) | Action::View(_) => Role::RadioButton,
        _ if checked => Role::CheckBox,
        _ if p.ui.menu.is_some() => Role::MenuItem,
        _ => Role::Button,
    };
    let mut node = Node::new(role);
    let selected = p.ui.labels.selected.contains(&i);
    if let Action::Track(index) = a {
        node.set_selected(p.ui.rows.selected(index));
    } else if checked || role == Role::RadioButton {
        node.set_toggled(selected.into());
    } else if selected {
        node.set_selected(true);
    }
    node.add_action(Request::Click);
    node
}

fn control(p: &Player, i: usize, a: Action) -> Node {
    match a {
        Action::Field => {
            let mut n = Node::new(Role::TextInput);
            n.set_value(p.ui.field_value());
            n.add_action(Request::SetValue);
            n
        }
        Action::Volume | Action::Seek | Action::Interval | Action::Slide(_) | Action::Line => {
            slider(p, a)
        }
        _ => button(p, i, a),
    }
}

fn status(p: &Player) -> Node {
    let mut n = Node::new(Role::Status);
    n.set_live(Live::Polite);
    n.set_value(view::status(p));
    if p.loader.busy() || p.ui.updates.busy() {
        n.set_busy();
    }
    n
}

fn window(ui: &Desktop) -> Node {
    let modal = ui.menu.is_some_and(view::modal);
    let mut root = Node::new(if modal { Role::Dialog } else { Role::Window });
    if modal {
        root.set_modal();
    }
    root.set_label(ui.menu.map_or("Bear Player", title));
    root
}

fn describe(p: &Player, i: usize) -> (NodeId, Node) {
    let (r, a) = p.ui.buttons[i];
    let text = name(p, i, a);
    let id = identify(p, a, &text);
    let mut node = control(p, i, a);
    node.set_label(text);
    node.set_bounds(bounds(r));
    if !node.is_disabled() {
        node.add_action(Request::Focus);
    }
    if let Some(key) = p.binding_for(a) {
        node.set_keyboard_shortcut(key);
    }
    (id, node)
}

fn focused(ui: &Desktop, i: usize) -> bool {
    if ui.menu.is_none()
        && ui.rows.active
        && let Action::Track(row) = ui.buttons[i].1
    {
        return ui.rows.cursor == Some(row);
    }
    ui.active_index() == Some(i)
}

pub(super) fn build(p: &Player, targets: &mut Vec<(NodeId, usize)>) -> TreeUpdate {
    let mut root = window(&p.ui);
    let mut focus = ROOT;
    let mut nodes = vec![(STATUS, status(p))];
    root.push_child(STATUS);
    let mut used = HashSet::from([ROOT, STATUS]);
    for (r, text) in &p.ui.labels.notes {
        let id = NodeId(nodes.len() as u64 + 2);
        used.insert(id);
        let mut n = Node::new(Role::Label);
        n.set_value(text.clone());
        n.set_bounds(bounds(*r));
        n.set_disabled();
        nodes.push((id, n));
        root.push_child(id);
    }
    for i in p.ui.focusable() {
        let (mut id, node) = describe(p, i);
        while !used.insert(id) {
            id.0 = id.0.wrapping_add(1);
        }
        if focused(&p.ui, i) {
            focus = id;
        }
        if !node.is_disabled() {
            targets.push((id, i));
        }
        root.push_child(id);
        nodes.push((id, node));
    }
    nodes.push((ROOT, root));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(ROOT)),
        tree_id: TreeId::ROOT,
        focus,
    }
}
