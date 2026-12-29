// Run separately from the parallel test harness. Count bytes still owned by
// Rust after the last Media handle and all decode buffers have been dropped.
use bear_player::Media;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

struct Meter;
#[global_allocator]
static ALLOCATOR: Meter = Meter;
static BYTES: AtomicUsize = AtomicUsize::new(0);
static BLOCKS: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: All pointer and layout arguments go directly to the same System
// allocator. Counters allocate nothing. The default realloc and alloc_zeroed
// implementations route through alloc and dealloc.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            BLOCKS.fetch_add(1, Relaxed);
            let old = BYTES.fetch_add(layout.size(), Relaxed);
            PEAK.fetch_max(old.wrapping_add(layout.size()), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        BYTES.fetch_sub(layout.size(), Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
    }
}

fn snapshot() -> (usize, usize) {
    (BYTES.load(Relaxed), BLOCKS.load(Relaxed))
}
fn cycle(path: &Path) {
    let mut m = Media::playback(path).unwrap();
    let midway = m.duration() * 0.5;
    if !m.frames.is_empty() {
        m.prepare(m.timeline.frame(midway, m.fps)).unwrap();
        m.prepare(0).unwrap();
    }
    if !m.samples.is_empty() {
        m.sample((m.rate as f64 * midway) as usize).unwrap();
        m.sample(0).unwrap();
    }
}

/// Threads that decoded end soon after the media is dropped, which does not
/// wait for them.
fn settled(want: Option<(usize, usize)>) -> (usize, usize) {
    let start = Instant::now();
    let mut last = snapshot();
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let now = snapshot();
        let calm = want.map_or(now == last && start.elapsed() > PATIENCE / 20, |w| w == now);
        if calm || start.elapsed() > PATIENCE {
            return now;
        }
        last = now
    }
}
const PATIENCE: Duration = Duration::from_secs(4);

fn main() {
    for name in std::env::args_os().skip(1) {
        let path = Path::new(&name);
        cycle(path);
        let before = settled(None);
        PEAK.store(before.0, Relaxed);
        for n in 1..=8 {
            cycle(path);
            assert_eq!(
                settled(Some(before)),
                before,
                "Rust allocations after cycle {n} of {name:?}"
            );
        }
        let peak = PEAK.load(Relaxed).saturating_sub(before.0);
        assert!(peak > 0);
        println!("{name:?} 8 cycles, peak {peak} bytes above baseline, zero retained");
    }
}
