//! Synchronization and reusable scratch storage for decoder jobs.
use std::{
    any::Any,
    sync::{Mutex, MutexGuard},
};

/// A lock whose data stays usable after a panic elsewhere.
pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Large working memory of jobs, one piece for each that runs at a time.
#[derive(Default)]
pub(crate) struct Tools(Mutex<Vec<Box<dyn Any + Send>>>);
impl Tools {
    pub fn take<T: Any + Send + Default>(&self) -> Box<T> {
        let mut all = lock(&self.0);
        let found = all.iter().position(|b| b.is::<T>());
        let found = found.map(|i| all.swap_remove(i));
        drop(all);
        found.and_then(|b| b.downcast().ok()).unwrap_or_default()
    }
    pub fn give<T: Any + Send>(&self, tool: Box<T>) {
        lock(&self.0).push(tool)
    }
}

#[test]
fn scratch_is_reused_by_type_only_after_return() {
    let tools = Tools::default();
    tools.give(Box::new(41u32));
    tools.give(Box::new(7u8));
    assert_eq!(*tools.take::<u16>(), 0);
    let value = tools.take::<u32>();
    assert_eq!(*value, 41);
    assert_eq!(*tools.take::<u32>(), 0);
    tools.give(value);
    assert_eq!(*tools.take::<u8>(), 7);
    assert_eq!(*tools.take::<u32>(), 41);
}
