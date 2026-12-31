//! Reuse scratch storage between jobs without sharing it while in use.

use super::*;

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
