//! Bounded per-queue undo, redo and reopening a recently closed tab.

use super::*;
use std::collections::VecDeque;
use std::sync::Arc;

const MAX_STEPS: usize = 32;
const MAX_PATHS: usize = 100_000;
const MAX_CLOSED: usize = 8;

#[derive(Default)]
pub(super) struct Edits {
    owner: Arc<()>,
    current: u64,
    saved: u64,
    next: u64,
    past: VecDeque<State>,
    future: VecDeque<State>,
}

struct State {
    paths: Vec<PathBuf>,
    index: usize,
    revision: u64,
}

type Queue<'a> = (&'a mut Vec<PathBuf>, &'a mut usize);

impl Edits {
    pub(super) fn dirty(&self) -> bool {
        self.current != self.saved
    }

    pub(super) fn saved(&mut self) {
        self.saved = self.current;
    }

    pub(super) fn record(&mut self, paths: &[PathBuf], index: usize) {
        self.past.push_back(State {
            paths: paths.to_owned(),
            index,
            revision: self.current,
        });
        self.future.clear();
        self.next = self.next.wrapping_add(1);
        self.current = self.next;
        let mut count = self.past.iter().map(|v| v.paths.len()).sum::<usize>();
        while self.past.len() > 1 {
            if self.past.len() <= MAX_STEPS && count <= MAX_PATHS {
                break;
            }
            count -= self.past.pop_front().unwrap().paths.len();
        }
    }

    fn move_to(&mut self, redo: bool, queue: Queue) -> bool {
        let (paths, idx) = queue;
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        let Some(mut state) = from.pop_back() else {
            return false;
        };
        std::mem::swap(paths, &mut state.paths);
        std::mem::swap(idx, &mut state.index);
        std::mem::swap(&mut self.current, &mut state.revision);
        to.push_back(state);
        true
    }
}

/// One queue revision. The identity moves with a parked or reopened tab.
pub(in crate::desktop) struct SaveTarget {
    owner: Arc<()>,
    revision: u64,
}

impl Library {
    pub(in crate::desktop) fn save_target(&self) -> SaveTarget {
        SaveTarget {
            owner: self.edits.owner.clone(),
            revision: self.edits.current,
        }
    }

    pub(in crate::desktop) fn matches_target(&self, target: &SaveTarget) -> bool {
        self.edits.current == target.revision && Arc::ptr_eq(&self.edits.owner, &target.owner)
    }

    pub(in crate::desktop) fn replaced(&mut self) {
        self.edits = Default::default();
    }

    pub(in crate::desktop) fn edited(&self) -> bool {
        self.edits.dirty()
    }

    pub(in crate::desktop) fn can_undo(&self, redo: bool) -> bool {
        if redo {
            !self.edits.future.is_empty()
        } else {
            !self.edits.past.is_empty()
        }
    }

    pub(in crate::desktop) fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    pub(super) fn remember_closed(&mut self, tab: Tab) {
        if self.closed.len() >= MAX_CLOSED {
            self.closed.remove(0);
        }
        self.closed.push(tab);
    }
}

impl Player {
    pub(in crate::desktop) fn record_edit(&mut self) {
        self.ui.lib.edits.record(&self.list, self.idx);
    }

    pub(in crate::desktop) fn revision(&mut self, redo: bool) {
        let before = self.list.get(self.idx).cloned();
        let running = self.playing;
        let edits = &mut self.ui.lib.edits;
        if !edits.move_to(redo, (&mut self.list, &mut self.idx)) {
            return;
        }
        self.cancel_import();
        self.ui.offset = 0;
        self.reset_order();
        if self.list.is_empty() {
            self.clear();
        } else if before.as_ref() != self.list.get(self.idx) {
            self.load(self.idx);
            self.playing &= running;
        }
    }

    pub(in crate::desktop) fn reopen_queue(&mut self) {
        if let Some(tab) = self.ui.lib.closed.pop() {
            self.switch_tab(None);
            self.show_tab(self.ui.lib.place, tab);
        }
    }

    pub(super) fn park_current(&mut self) -> Tab {
        let lib = &mut self.ui.lib;
        let current = self
            .media
            .as_ref()
            .filter(|m| !m.source.live)
            .map(|_| self.pos);
        Tab {
            name: lib.title().to_string(),
            paths: std::mem::take(&mut self.list),
            idx: self.idx,
            position: lib.pending.take().or(current),
            offset: self.ui.offset,
            query: std::mem::take(&mut lib.query),
            filter: lib.filter,
            edits: std::mem::take(&mut lib.edits),
        }
    }
}

#[test]
fn revisions_keep_duplicate_indices_and_discard_a_redo_branch() {
    let mut changes = Edits::default();
    let mut paths = vec![PathBuf::from("A"); 3];
    let mut idx = 2;
    changes.record(&paths, idx);
    paths.remove(0);
    idx = 1;
    changes.saved();
    assert!(changes.move_to(false, (&mut paths, &mut idx)));
    assert_eq!((idx, paths.len()), (2, 3));
    assert!(changes.dirty());
    assert!(changes.move_to(true, (&mut paths, &mut idx)));
    assert!(!changes.dirty());
    assert!(changes.move_to(false, (&mut paths, &mut idx)));
    changes.record(&paths, idx);
    assert!(changes.dirty());
    assert!(!changes.move_to(true, (&mut paths, &mut idx)));
}

#[test]
fn save_reply_belongs_only_to_the_captured_tab_revision() {
    let paths = [PathBuf::from("same.mkv")];
    let mut first = Library::default();
    let mut second = Library::default();
    first.edits.record(&paths, 0);
    second.edits.record(&paths, 0);
    let target = first.save_target();
    assert!(first.matches_target(&target));
    assert!(!second.matches_target(&target));
    std::mem::swap(&mut first.edits, &mut second.edits);
    assert!(second.matches_target(&target));
    second.edits.record(&paths, 0);
    assert!(!second.matches_target(&target));
    second.replaced();
    second.edits.record(&paths, 0);
    assert!(!second.matches_target(&target));
}
