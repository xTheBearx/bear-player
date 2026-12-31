//! Parse the keyboard and wheel commands allowed in bindings.txt.

use super::*;
#[derive(Default)]
pub struct Bindings {
    keys: Vec<(K, bool, Action)>,
    pub(super) aliases: Vec<(K, bool, usize)>,
    wheel: [Option<Action>; 2],
}

pub(super) const COMMANDS: &[(&str, Action)] = &[
    ("pause", Action::Key(K::Space)),
    ("stop", Action::Key(K::S)),
    ("next", Action::Key(K::N)),
    ("previous", Action::Key(K::P)),
    ("volume_up", Action::Key(K::Up)),
    ("volume_down", Action::Key(K::Down)),
    ("seek_forward", Action::Key(K::Right)),
    ("seek_backward", Action::Key(K::Left)),
    ("frame_forward", Action::Key(K::Period)),
    ("frame_backward", Action::Key(K::Comma)),
    ("fullscreen", Action::Key(K::F)),
    ("mute", Action::Key(K::M)),
    ("captions", Action::Key(K::C)),
    ("screenshot", Action::Key(K::F8)),
    ("queue", Action::ToggleQueue),
    ("details", Action::Details),
    ("reload", Action::Reload),
    ("slower", Action::Key(K::Minus)),
    ("faster", Action::Key(K::Equals)),
    ("open", Action::Dialog(Dialog::Open)),
    ("repeat", Action::Key(K::R)),
    ("shuffle", Action::Key(K::X)),
    ("picture_in_picture", Action::Key(K::Y)),
    ("bookmark", Action::Menu(Menu::Bookmark)),
    ("search", Action::Menu(Menu::Search)),
    ("disabled", Action::Hide),
];

fn action(s: &str) -> Option<Action> {
    COMMANDS.iter().find(|(name, _)| s == *name).map(|v| v.1)
}
impl Bindings {
    pub(super) fn parse(s: &str) -> Result<Self, String> {
        let mut bindings = Self::default();
        for (i, line) in s.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let error = || format!("Check bindings.txt line {}", i + 1);
            let (key, command) = line.split_once('=').ok_or_else(error)?;
            let action = action(command.trim()).ok_or_else(error)?;
            let name = key.trim();
            match name {
                "WheelUp" => bindings.wheel[0] = Some(action),
                "WheelDown" => bindings.wheel[1] = Some(action),
                _ => {
                    let name = name.to_lowercase();
                    let ctrl = name.starts_with("ctrl+");
                    let key = K::from_name(name.strip_prefix("ctrl+").unwrap_or(&name))
                        .ok_or_else(error)?;
                    if key == K::Escape {
                        return Err(error());
                    }
                    bindings.keys.push((key, ctrl, action))
                }
            }
        }
        Ok(bindings)
    }
    pub(super) fn lookup_file(&self, k: K, ctrl: bool) -> Option<Action> {
        self.keys
            .iter()
            .rev()
            .find(|(key, modifier, _)| (*key, *modifier) == (k, ctrl))
            .map(|entry| entry.2)
    }

    pub(super) fn lookup(&self, k: K, ctrl: bool) -> Option<Action> {
        self.lookup_file(k, ctrl).or_else(|| {
            let mut aliases = self.aliases.iter();
            let found = aliases.find(|&&(a, b, _)| (a, b) == (k, ctrl))?;
            Some(COMMANDS.get(found.2)?.1)
        })
    }
    pub(super) fn wheel(&self, y: i32) -> Option<Action> {
        if y == 0 {
            None
        } else {
            self.wheel[(y < 0) as usize]
        }
    }
}
#[test]
fn mapping() {
    let b = Bindings::parse("Ctrl+J = next\nWheelDown = seek_backward\nSpace = stop").unwrap();
    assert!(matches!(b.lookup(K::J, true), Some(Action::Key(K::N))));
    assert!(b.lookup(K::J, false).is_none());
    assert!(matches!(b.wheel(-1), Some(Action::Key(K::Left))));
    assert!(Bindings::parse("J = junk").is_err());
}
