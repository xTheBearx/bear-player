//! One decision for all affected queues, including asynchronous saves.

use super::*;

#[derive(Clone, Copy)]
pub(in crate::desktop) enum Decision {
    Save,
    Discard,
    Cancel,
}

pub(super) enum Pending {
    Quit(bool),
    Close(usize),
    Replace(playlist::Pending),
    History,
    Recovery,
}

impl Library {
    #[cfg(test)]
    pub(in crate::desktop) fn replacing_queue(&self) -> bool {
        matches!(self.pending_action, Some(Pending::Replace(_)))
    }

    #[cfg(test)]
    pub(in crate::desktop) fn quitting_player(&self) -> bool {
        matches!(self.pending_action, Some(Pending::Quit(false)))
    }

    fn edits_at(&self, index: usize) -> Option<&edits::Edits> {
        if index == self.place {
            return Some(&self.edits);
        }
        let i = index.checked_sub(usize::from(index > self.place))?;
        Some(&self.parked.get(i)?.edits)
    }

    fn affected(&self, job: &Pending) -> Vec<usize> {
        let range = match job {
            Pending::Quit(_) => 0..=self.parked.len(),
            Pending::Close(i) => *i..=*i,
            Pending::Replace(..) => self.place..=self.place,
            _ => return vec![],
        };
        range
            .filter(|i| self.edits_at(*i).is_some_and(edits::Edits::dirty))
            .collect()
    }

    pub(in crate::desktop) fn question(&self) -> Option<(&'static str, usize)> {
        let job = self.pending_action.as_ref()?;
        let text = match job {
            Pending::History => "Clear the list of recently played files?",
            Pending::Recovery => "Delete the interrupted session record?",
            Pending::Quit(true) => "Save edited queues before restarting?",
            Pending::Quit(false) => "Save edited queues before quitting?",
            Pending::Close(_) => "Save changes before closing this queue?",
            Pending::Replace(..) => "Save changes before replacing this queue?",
        };
        Some((text, self.affected(job).len()))
    }
}

impl Player {
    fn defer(&mut self, job: Pending) -> bool {
        if self.ui.lib.pending_action.is_some() {
            return true;
        }
        self.let_go();
        self.ui.lib.pending_action = Some(job);
        self.ui.menu = Some(Menu::Unsaved);
        self.ui.page = 0;
        self.ui.beside = Default::default();
        self.ui.focus = None;
        true
    }

    pub(in crate::desktop) fn defer_queue_action(&mut self, a: Action) -> bool {
        let asking = self.ui.menu == Some(Menu::Unsaved);
        match a {
            Action::Resolve(choice) if asking => self.resolve(choice),
            Action::Resolve(_) => (),
            Action::Hide if asking => self.resolve(Decision::Cancel),
            _ if asking => (),
            Action::Forget => return self.defer(Pending::History),
            Action::DiscardQueue => return self.defer(Pending::Recovery),
            Action::CloseTab(i) => {
                let job = Pending::Close(i);
                let dirty = !self.ui.lib.affected(&job).is_empty();
                return dirty && self.defer(job);
            }
            _ => return false,
        }
        true
    }

    pub(in crate::desktop) fn confirm_exit(&mut self, restart: bool) -> bool {
        let job = Pending::Quit(restart);
        if self.ui.lib.affected(&job).is_empty() {
            return true;
        }
        self.defer(job);
        false
    }

    pub(in crate::desktop) fn prepare_replace(&mut self, batch: playlist::Pending) {
        self.defer(Pending::Replace(batch));
    }

    fn resolve(&mut self, choice: Decision) {
        if matches!(choice, Decision::Cancel) {
            self.save_cancelled();
            return;
        }
        if self.ui.lib.saving {
            return;
        }
        if matches!(choice, Decision::Save) {
            self.save_next();
        } else {
            self.complete_decision();
        }
    }

    pub(in crate::desktop) fn save_cancelled(&mut self) {
        self.ui.lib.pending_action = None;
        self.ui.lib.saving = false;
        if self.ui.menu == Some(Menu::Unsaved) {
            self.ui.menu = None;
        }
    }

    pub(in crate::desktop) fn playlist_saved(&mut self) {
        self.ui.lib.edits.saved();
        if std::mem::take(&mut self.ui.lib.saving) {
            self.save_next();
        }
    }

    fn save_next(&mut self) {
        let Some(job) = &self.ui.lib.pending_action else {
            return;
        };
        let Some(&index) = self.ui.lib.affected(job).first() else {
            return self.complete_decision();
        };
        if self.ui.asking.is_some() {
            self.msg = "Finish the open file dialog first".into();
            return;
        }
        self.switch_tab(Some(index));
        self.ui.lib.saving = true;
        self.ui.menu = Some(Menu::Unsaved);
        self.dialog(Dialog::Save);
        if self.ui.asking.is_none() {
            self.save_cancelled();
        }
    }

    fn complete_decision(&mut self) {
        self.ui.menu = None;
        match self.ui.lib.pending_action.take() {
            Some(Pending::Quit(true)) => {
                self.ui.menu = Some(Menu::Updates);
                self.ui.updates.install()
            }
            Some(Pending::Quit(false)) => self.ui.lib.exit = true,
            Some(Pending::Replace(batch)) => {
                self.ui.lib.edits.saved();
                self.add_files(batch)
            }
            Some(Pending::Close(i)) => self.close_tab(i),
            Some(Pending::History) => self.clear_recent(),
            Some(Pending::Recovery) => self.session_discard(),
            None => (),
        }
    }
}

#[test]
fn only_edited_tabs_take_part_in_save_all() {
    let mut lib = Library::default();
    lib.parked.push(Tab::default());
    lib.parked.push(Tab::default());
    lib.place = 1;
    lib.edits.record(&[], 0);
    lib.parked[1].edits.record(&[], 0);
    assert_eq!(lib.affected(&Pending::Quit(false)), [1, 2]);
    assert_eq!(lib.affected(&Pending::Quit(true)), [1, 2]);
    assert_eq!(lib.affected(&Pending::Close(2)), [2]);
    assert!(lib.affected(&Pending::Close(0)).is_empty());
}
