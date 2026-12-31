//! Stage caption choices separately from the active tracks and timing.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Font,
    Size,
    Color,
    Outline,
    Background,
    Position,
}

impl Field {
    pub const ALL: [Self; 6] = [
        Self::Font,
        Self::Size,
        Self::Color,
        Self::Outline,
        Self::Background,
        Self::Position,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::Size => "Size",
            Self::Color => "Color",
            Self::Outline => "Outline",
            Self::Background => "Background",
            Self::Position => "Position",
        }
    }

    fn count(self, fonts: usize) -> usize {
        match self {
            Self::Font => 1 + fonts,
            Self::Size => SIZES.len(),
            Self::Color => COLORS.len(),
            Self::Outline => 4,
            Self::Background => ALPHA.len(),
            Self::Position => POS.len(),
        }
    }

    pub fn labels(self) -> Vec<String> {
        match self {
            Self::Size => SIZES.map(|v| v.to_string()).into(),
            Self::Color => ["Auto", "", "", "", ""].map(String::from).into(),
            Self::Outline => (0..4).map(|n| format!("{n} px")).collect(),
            Self::Background => {
                let values = [0, 40, 75, 100];
                values.map(|v| format!("{v}%")).into()
            }
            Self::Position => POS.map(String::from).into(),
            Self::Font => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Apply,
    Cancel,
    Reset,
    Pick(Field, usize),
    ToggleFont,
    DismissList,
    Cursor(usize),
    Focus(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Appearance(pub(super) [usize; Field::ALL.len()]);

impl Default for Appearance {
    fn default() -> Self {
        // Automatic font, 21, automatic color, 0 px, 75%, automatic position.
        Self([0, 1, 0, 0, 2, 0])
    }
}

impl Appearance {
    pub fn value(self, field: Field) -> usize {
        self.0[field as usize]
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Editor {
    pub(super) draft: Appearance,
    pub focus: Option<usize>,
    pub cursor: Option<usize>,
}

impl Captions {
    pub fn begin_style(&mut self) {
        self.editor = Editor {
            draft: self.applied,
            ..Editor::default()
        };
    }

    pub fn selected(&self, field: Field) -> usize {
        self.editor.draft.value(field)
    }

    pub fn font_label(&self, index: usize) -> String {
        if index == 0 {
            return "Automatic".to_owned();
        }
        self.fonts
            .get(index - 1)
            .and_then(|f| f.name())
            .filter(|name| !name.trim().is_empty())
            .map_or_else(|| format!("Embedded font {index}"), String::from)
    }

    /// Apply is the only path from a draft into the renderer.
    pub fn edit(&mut self, edit: Edit) -> bool {
        let e = &mut self.editor;
        let cursor = e.cursor.take();
        match edit {
            Edit::Apply => self.applied = e.draft,
            Edit::Cancel => e.draft = self.applied,
            Edit::DismissList => (),
            Edit::Reset => e.draft = Appearance::default(),
            Edit::Focus(i) => e.focus = Some(i),
            Edit::Cursor(i) => e.cursor = Some(i.min(self.fonts.len())),
            Edit::ToggleFont => {
                e.focus = Some(0);
                let i = e.draft.value(Field::Font);
                e.cursor = cursor.is_none().then_some(i);
            }
            Edit::Pick(field, i) => {
                if i < field.count(self.fonts.len()) {
                    e.draft.0[field as usize] = i;
                    e.focus = Some(field as usize);
                }
            }
        }
        matches!(edit, Edit::Apply | Edit::Cancel)
    }

    pub fn style_wheel(&mut self, y: i32) {
        if let Some(i) = self.editor.cursor {
            self.edit(Edit::Cursor(i.saturating_add_signed(-(y as isize))));
        }
    }

    pub fn style_key(&self, key: K) -> Option<Edit> {
        let fonts = self.fonts.len();
        if let Some(i) = self.editor.cursor {
            return list_key(key, i, fonts);
        }
        let focus = self.editor.focus;
        let i = focus.unwrap_or(0);
        let rows = Field::ALL.len() + 3;
        let next = focus.map_or(0, |v| (v + 1) % rows);
        match key {
            K::Escape => Some(Edit::Cancel),
            K::Return | K::KpEnter if i >= Field::ALL.len() => activate(i),
            K::Return | K::KpEnter => Some(Edit::Apply),
            K::Up => Some(Edit::Focus((i + rows - 1) % rows)),
            K::Down | K::Tab => Some(Edit::Focus(next)),
            K::Space => activate(i),
            _ => {
                let field = *Field::ALL.get(i)?;
                let last = field.count(fonts) - 1;
                let current = self.selected(field);
                let selected = step(key, current, last)?;
                Some(Edit::Pick(field, selected))
            }
        }
    }
}

fn step(key: K, i: usize, last: usize) -> Option<usize> {
    Some(match key {
        K::Left => i.saturating_sub(1),
        K::Right => (i + 1).min(last),
        K::Home => 0,
        K::End => last,
        _ => return None,
    })
}

fn activate(i: usize) -> Option<Edit> {
    if i == Field::Font as usize {
        return Some(Edit::ToggleFont);
    }
    let index = i.checked_sub(Field::ALL.len())?;
    [Edit::Reset, Edit::Apply, Edit::Cancel].get(index).copied()
}

fn list_key(key: K, i: usize, last: usize) -> Option<Edit> {
    match key {
        K::Escape | K::Tab => Some(Edit::DismissList),
        K::Return | K::KpEnter | K::Space => Some(Edit::Pick(Field::Font, i)),
        K::Up => Some(Edit::Cursor(i.saturating_sub(1))),
        K::Down => Some(Edit::Cursor((i + 1).min(last))),
        _ => step(key, i, last).map(Edit::Cursor),
    }
}
