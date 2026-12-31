//! Direct3D texture layout, lifetime and key transitions. Keeping these
//! decisions independent of the driver allows headless regression tests.
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    width: u32,
    height: u32,
    format: u32,
}

impl Layout {
    pub fn new(
        size: (usize, usize),
        allocation: [u32; 2],
        depth: usize,
        format: u32,
    ) -> Option<Self> {
        let width = u32::try_from(size.0).ok()?;
        let height = u32::try_from(size.1).ok()?;
        let fits = |v, n| v > 0 && v <= n && v % 2 == 0;
        if !fits(width, allocation[0]) || !fits(height, allocation[1]) {
            return None;
        }
        matches!((depth, format), (8, 103) | (10, 104)).then_some(Self {
            width,
            height,
            format,
        })
    }

    pub fn desc(self) -> [u32; 11] {
        // DEFAULT, SHADER_RESOURCE, no CPU access, keyed NT handle.
        let Self {
            width,
            height,
            format,
        } = self;
        [width, height, 1, 1, format, 1, 0, 0, 8, 0, 0x900]
    }

    pub fn region(self) -> [u32; 6] {
        [0, 0, 0, self.width, self.height, 1]
    }
}

/// Limit both the number of textures and their combined allocation.
const LIMIT: usize = 8;
const BUDGET: u64 = 192 * 1024 * 1024;

impl Layout {
    fn bytes(self) -> u64 {
        let pixels = u64::from(self.width) * u64::from(self.height);
        let bytes = if self.format == 103 {
            pixels / 2
        } else {
            pixels
        };
        bytes.saturating_mul(3)
    }
}

pub(super) struct Pool<T> {
    entries: Vec<(Layout, Arc<T>)>,
    failed: bool,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            failed: false,
        }
    }
}

impl<T> Pool<T> {
    pub fn disable(&mut self) {
        self.entries.clear();
        self.failed = true;
    }

    pub fn lease(
        &mut self,
        layout: Layout,
        create_texture: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<T>> {
        if self.failed {
            return None;
        }
        // Only the pool issues new references. The renderer, queued frames
        // and screenshot jobs each keep a lease until their last use.
        self.entries
            .retain(|(key, item)| *key == layout || held(item));
        for (key, item) in &self.entries {
            if *key == layout && !held(item) {
                return Some(item.clone());
            }
        }
        let used: u64 = self.entries.iter().map(|(l, _)| l.bytes()).sum();
        if self.entries.len() >= LIMIT || layout.bytes() > BUDGET - used {
            return None;
        }
        let Some(value) = create_texture() else {
            self.disable();
            return None;
        };
        let item = Arc::new(value);
        self.entries.push((layout, item.clone()));
        Some(item)
    }
}

fn held<T>(item: &Arc<T>) -> bool {
    Arc::strong_count(item) != 1
}

/// AcquireSync can return positive timeout and abandoned status codes.
/// Only an exact success conveys ownership. A discarded frame and a
/// released renderer both leave the same key for the next producer.
pub(super) trait Transfer {
    fn acquire(&self, key: u64) -> i32;
    fn copy(&self) -> bool;
    fn release(&self, key: u64) -> i32;
}

pub(super) fn publish(key: &mut u64, gpu: &impl Transfer) -> bool {
    if gpu.acquire(*key) != 0 {
        return false;
    }
    let copied = gpu.copy();
    let released = gpu.release(1);
    *key = 1;
    copied && released == 0
}

#[cfg(test)]
mod tests;
