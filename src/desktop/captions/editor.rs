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

    pub fn count(self, fonts: usize) -> usize {
        match self {
            Self::Font => 1 + fonts,
            Self::Size => SIZES.len(),
            Self::Color => COLORS.len(),
            Self::Outline => 4,
            Self::Background => ALPHA.len(),
            Self::Position => POS.len(),
        }
    }

    pub fn dropdown(self, fonts: usize) -> bool {
        // The automatic font is a choice too. Embedded faces may arrive
        // after the first picture while this dialog is already open.
        !(2..=4).contains(&self.count(fonts))
    }

    pub fn labels(self) -> Vec<String> {
        match self {
            Self::Size => SIZES.map(|v| v.to_string()).into(),
            Self::Color => COLORS.map(|(name, _)| name.to_string()).into(),
            Self::Outline => (0..4).map(|n| format!("{n} px")).collect(),
            Self::Background => {
                let values = [0, 40, 75, 100];
                values.map(|v| format!("{v} %")).into()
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
    Toggle(Field),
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
    // A screen reader may focus a radio option before activating it.
    option: Option<usize>,
    prefix: String,
    typed: Option<Instant>,
}

impl Editor {
    fn toggle(&mut self, field: Field, open: Option<Field>, fonts: usize) {
        self.focus = Some(field as usize);
        if open != Some(field) && field.dropdown(fonts) {
            self.cursor = Some(self.draft.value(field));
        }
    }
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

    pub fn field_label(&self, field: Field, i: usize) -> String {
        if field == Field::Font {
            return self.font_label(i);
        }
        field.labels().get(i).cloned().unwrap_or_default()
    }

    pub fn option_labels(&self, field: Field) -> Vec<String> {
        if field != Field::Font {
            return field.labels();
        }
        // Keep even long, similarly named faces distinct after ellipsizing.
        let mut names = vec!["Auto".to_owned()];
        for i in 1..=self.fonts.len() {
            let name = self.font_label(i);
            names.push(format!("{i} · {name}"));
        }
        names
    }

    pub fn focused_field(&self) -> Option<Field> {
        Field::ALL.get(self.editor.focus?).copied()
    }

    pub fn focus_control(&mut self, edit: Edit) {
        let buttons = Field::ALL.len();
        let i = match edit {
            Edit::Toggle(field) | Edit::Pick(field, _) => field as usize,
            Edit::Reset => buttons,
            Edit::Apply => buttons + 1,
            Edit::Cancel => buttons + 2,
            _ => return,
        };
        self.edit(Edit::Focus(i));
        if let Edit::Pick(field, index) = edit {
            if field.dropdown(self.fonts.len()) {
                self.edit(Edit::Cursor(index));
            } else {
                self.editor.option = Some(index);
            }
        }
    }

    pub fn focused_option(&self, field: Field) -> usize {
        self.editor
            .option
            .filter(|_| self.focused_field() == Some(field))
            .unwrap_or_else(|| self.selected(field))
    }

    pub fn list_cursor(&self) -> Option<usize> {
        let field = self.focused_field()?;
        self.editor
            .cursor
            .filter(|_| field.dropdown(self.fonts.len()))
    }

    pub fn style_text(&mut self, text: &str) {
        let accepts = |f: &Field| *f == Field::Font || f.dropdown(self.fonts.len());
        let Some(field) = self.focused_field().filter(accepts) else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let editor = &mut self.editor;
        if editor.typed.is_none_or(|t| t.elapsed().as_millis() > 1000) {
            editor.prefix.clear();
        }
        editor.typed = Some(Instant::now());
        if editor.prefix.len() < 32 {
            editor.prefix.push_str(&text.to_lowercase());
        }
        let count = field.count(self.fonts.len());
        let found = (0..count).find(|&i| {
            let name = self.field_label(field, i).to_lowercase();
            name.starts_with(&self.editor.prefix)
        });
        if let Some(i) = found {
            if self.list_cursor().is_some() {
                self.editor.cursor = Some(i);
            } else {
                self.editor.option = None;
                self.editor.draft.0[field as usize] = i;
            }
        }
    }

    pub fn font_label(&self, index: usize) -> String {
        if index == 0 {
            return "Automatic".to_owned();
        }
        self.fonts
            .get(index - 1)
            .and_then(|f| f.name())
            .filter(|name| !name.trim().is_empty())
            .map_or_else(
                || format!("Embedded font {index}"),
                |s| s.split_whitespace().collect::<Vec<_>>().join(" "),
            )
    }

    /// Apply is the only path from a draft into the renderer.
    pub fn edit(&mut self, edit: Edit) -> bool {
        let current = self.focused_field().unwrap_or(Field::Font);
        let e = &mut self.editor;
        e.prefix.clear();
        let cursor = e.cursor.take();
        e.option = None;
        match edit {
            Edit::Apply => self.applied = e.draft,
            Edit::Cancel => e.draft = self.applied,
            Edit::DismissList => (),
            Edit::Reset => e.draft = Appearance::default(),
            Edit::Focus(i) => e.focus = Some(i),
            Edit::Cursor(i) => {
                e.cursor = Some(i.min(current.count(self.fonts.len()) - 1));
            }
            Edit::Toggle(field) => e.toggle(field, cursor.map(|_| current), self.fonts.len()),
            Edit::Pick(field, i) => {
                if i < field.count(self.fonts.len()) {
                    e.draft.0[field as usize] = i;
                    e.focus = Some(field as usize);
                }
            }
        }
        matches!(edit, Edit::Apply | Edit::Cancel)
    }

    pub fn list_start(cursor: usize, shown: usize, total: usize) -> usize {
        cursor
            .saturating_sub(shown / 2)
            .min(total.saturating_sub(shown))
    }

    pub fn scroll_list(&mut self, first: usize, shown: usize) {
        let (Some(cursor), Some(field)) = (self.list_cursor(), self.focused_field()) else {
            return;
        };
        let count = field.count(self.fonts.len());
        if first == Self::list_start(cursor, shown, count) {
            return;
        }
        let index = if first == 0 {
            0
        } else if first >= count.saturating_sub(shown) {
            count - 1
        } else {
            first + shown / 2
        };
        self.edit(Edit::Cursor(index));
    }

    pub fn style_wheel(&mut self, y: i32) {
        if let Some(i) = self.list_cursor() {
            self.edit(Edit::Cursor(i.saturating_add_signed(-(y as isize))));
        }
    }

    fn traverse(&self, backwards: bool) -> Edit {
        let rows = Field::ALL.len() + 3;
        let i = self.editor.focus;
        let next = if backwards {
            (i.unwrap_or(0) + rows - 1) % rows
        } else {
            i.map_or(0, |v| (v + 1) % rows)
        };
        Edit::Focus(next)
    }

    pub fn style_key(&self, key: K, shift: bool) -> Option<Edit> {
        // Leaving a list abandons the unconfirmed cursor as well as moving
        // focus. The whole field is one Tab stop, open or closed.
        if key == K::Tab {
            return Some(self.traverse(shift));
        }
        let fonts = self.fonts.len();
        if let Some(i) = self.list_cursor() {
            let field = self.focused_field()?;
            return list_key(key, i, field.count(fonts) - 1, field);
        }
        let i = self.editor.focus.unwrap_or(0);
        match key {
            K::Escape => Some(Edit::Cancel),
            K::Return | K::KpEnter if i >= Field::ALL.len() => activate(i, fonts),
            K::Return | K::KpEnter => Some(Edit::Apply),
            K::Up | K::Down if self.focused_field().is_some() => self.step_choice(key),
            K::Up => Some(self.traverse(true)),
            K::Down => Some(self.traverse(false)),
            K::Space => self.activate_option().or_else(|| activate(i, fonts)),
            _ => self.step_choice(key),
        }
    }

    fn activate_option(&self) -> Option<Edit> {
        Some(Edit::Pick(self.focused_field()?, self.editor.option?))
    }

    fn step_choice(&self, key: K) -> Option<Edit> {
        let field = self.focused_field()?;
        let last = field.count(self.fonts.len()) - 1;
        let i = step(key, self.focused_option(field), last)?;
        Some(Edit::Pick(field, i))
    }
}

fn step(key: K, i: usize, last: usize) -> Option<usize> {
    Some(match key {
        K::Left | K::Up => i.saturating_sub(1),
        K::Right | K::Down => (i + 1).min(last),
        K::Home => 0,
        K::End => last,
        _ => return None,
    })
}

fn activate(i: usize, fonts: usize) -> Option<Edit> {
    if let Some(&field) = Field::ALL.get(i) {
        return field.dropdown(fonts).then_some(Edit::Toggle(field));
    }
    let index = i.checked_sub(Field::ALL.len())?;
    [Edit::Reset, Edit::Apply, Edit::Cancel].get(index).copied()
}

fn list_key(key: K, i: usize, last: usize, field: Field) -> Option<Edit> {
    match key {
        K::Escape => Some(Edit::DismissList),
        K::Return | K::KpEnter | K::Space => Some(Edit::Pick(field, i)),
        K::Up => Some(Edit::Cursor(i.saturating_sub(1))),
        K::Down => Some(Edit::Cursor((i + 1).min(last))),
        _ => step(key, i, last).map(Edit::Cursor),
    }
}
