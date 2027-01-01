//! Resolve a search result back to the live menu that offered it.
use super::*;

mod availability;
#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Entry {
    pub name: String,
    pub shortcut: String,
    pub enabled: bool,
    pub owner: Menu,
    pub position: usize,
    pub action: Action,
}

impl Entry {
    fn same(&self, other: &Self) -> bool {
        self.owner == other.owner
            && self.name == other.name
            && keys::same(self.action, other.action)
    }
}

#[derive(Default)]
pub(super) struct Commands {
    pub query: String,
    pub from_guide: bool,
    pub results: Vec<Entry>,
    pub cursor: Option<usize>,
    all: Vec<Entry>,
    generation: u64,
    capacity: usize,
    pending: bool,
}

impl Commands {
    fn update(&mut self, rows: Vec<Entry>, generation: u64) {
        let old = self.cursor.and_then(|i| self.results.get(i));
        let initial = self.all.is_empty();
        let same = rows.len() == self.all.len()
            && rows
                .iter()
                .zip(&self.all)
                .all(|(a, b)| a.same(b) && a.enabled == b.enabled && a.shortcut == b.shortcut);
        if same && self.generation == generation {
            return;
        }
        let keep = old.cloned();
        self.generation = generation;
        self.all = rows;
        self.filter();
        if !initial {
            self.cursor =
                keep.and_then(|e| self.results.iter().position(|r| r.enabled && r.same(&e)));
        }
    }

    pub fn filter(&mut self) {
        let matches = self
            .all
            .iter()
            .filter(|e| editor::matches_all(&e.name, &self.query));
        self.results = matches.cloned().collect();
        self.cursor = self.results.iter().position(|e| e.enabled);
        // Invalidate old pointer targets until the matching list is drawn.
        self.pending = true;
    }

    fn step(&mut self, up: bool) {
        let n = self.results.len();
        let mut i = self
            .cursor
            .unwrap_or(if up { 0 } else { n.saturating_sub(1) });
        for _ in 0..n {
            i = if up { (i + n - 1) % n } else { (i + 1) % n };
            if self.results[i].enabled {
                self.cursor = Some(i);
                return;
            }
        }
        self.cursor = None;
    }

    fn reveal(&self, page: usize) -> usize {
        let Some(row) = self.cursor else { return page };
        page.min(row)
            .max((row + 1).saturating_sub(self.capacity.max(1)))
    }

    fn visible(&mut self, first: usize, capacity: usize) -> usize {
        let resize = self.capacity != capacity;
        self.capacity = capacity.max(1);
        let last = self.results.len().saturating_sub(self.capacity);
        let start = if resize { self.reveal(first) } else { first }.min(last);
        let mut shown = start..start + self.capacity.min(self.results.len());
        if self.cursor.is_some_and(|i| !shown.contains(&i)) {
            self.cursor = shown.find(|&i| self.results[i].enabled);
        }
        self.pending = false;
        start
    }

    pub fn painted(&self, a: Action) -> Option<Action> {
        if self.pending && matches!(a, Action::RunCommand(_)) {
            return None;
        }
        Some(a)
    }

    pub fn submit(&self) -> Action {
        self.cursor.map_or(Action::Keep, Action::RunCommand)
    }
}

impl Desktop {
    pub(super) fn move_command(&mut self, up: bool) {
        self.commands.step(up);
        self.page = self.commands.reveal(self.page);
    }

    pub(super) fn focus_command(&mut self, i: usize) {
        if self.commands.results.get(i).is_some_and(|e| e.enabled) {
            self.commands.cursor = Some(i);
            self.page = self.commands.reveal(self.page);
        }
    }
}

impl Player {
    pub(super) fn begin_commands(&mut self, old: Option<Menu>) {
        self.ui.commands = Commands {
            from_guide: old == Some(Menu::Guide),
            ..Commands::default()
        };
        let rows = self.command_items();
        self.ui.commands.update(rows, self.ui.generation);
    }

    pub(super) fn refresh_commands(&mut self, capacity: usize) {
        let rows = self.command_items();
        let ui = &mut self.ui;
        ui.commands.update(rows, ui.generation);
        ui.page = ui.commands.visible(ui.page, capacity);
    }

    fn live_command(&self, index: usize) -> Option<Entry> {
        let commands = &self.ui.commands;
        if self.ui.menu != Some(Menu::Commands) || commands.generation != self.ui.generation {
            return None;
        }
        let old = commands.results.get(index).filter(|e| e.enabled)?;
        self.command_items()
            .into_iter()
            .find(|e| e.enabled && e.same(old))
    }

    pub(super) fn run_command(&mut self, index: usize, c: &mut WindowCanvas) -> Result<(), String> {
        let Some(row) = self.live_command(index) else {
            return Ok(());
        };
        // Re-enter through the original owner. Guarded repair, decoder,
        // queue and update commands retain all their normal preconditions.
        self.action(Action::Menu(row.owner), c)?;
        if self.ui.menu != Some(row.owner) {
            return Ok(());
        }
        match row.action {
            Action::Beside(side) => {
                self.ui.page = row.position;
                self.ui.command_side(side);
                return Ok(());
            }
            Action::Choose(kind, _) => self.ui.command_side(dials::Side::Choice(kind)),
            Action::Slide(dial) => {
                self.ui.focus = Some(dial);
                self.ui.reveal = true;
                return Ok(());
            }
            _ => (),
        }
        self.action(row.action, c)
    }
}

impl Desktop {
    fn command_side(&mut self, side: dials::Side) {
        self.beside.nav.owner = self.menu;
        self.beside.nav.keyboard = true;
        self.beside.select(Some(side));
    }
}
