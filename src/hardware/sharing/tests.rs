//! Exercise the D3D11 transfer contract with no GPU or operating system calls.
use super::*;
use std::cell::RefCell;

fn layout(w: usize, h: usize) -> Layout {
    Layout::new((w, h), [8192, 8192], 8, 103).unwrap()
}

#[test]
fn copy_visible_rectangle_without_decoder_padding_or_cpu_access() {
    let a = Layout::new((1920, 1080), [1920, 1088], 8, 103).unwrap();
    assert_eq!(a.region(), [0, 0, 0, 1920, 1080, 1]);
    assert_eq!(a.desc(), [1920, 1080, 1, 1, 103, 1, 0, 0, 8, 0, 0x900]);
    assert_eq!(a.bytes(), 3_110_400);
    let b = Layout::new((3840, 2160), [3840, 2176], 10, 104).unwrap();
    assert_eq!(b.desc()[4], 104);
    assert_eq!(b.bytes(), 24_883_200);
}

#[test]
fn incompatible_dimensions_and_depth_stay_on_readback() {
    let cases = [(0, 2), (1, 2), (2, 1), (10, 2), (2, 10), (usize::MAX, 4)];
    for size in cases {
        assert!(Layout::new(size, [8, 8], 8, 103).is_none());
    }
    for (depth, format) in [(10, 103), (8, 104), (12, 104), (8, 0)] {
        assert!(Layout::new((4, 4), [8, 8], depth, format).is_none());
    }
}

#[test]
fn no_reuse_until_redraws_and_snapshots_finish() {
    let mut pool = Pool::default();
    let layout = layout(1920, 1080);
    let first = pool.lease(layout, || Some(1)).unwrap();
    let snapshot = first.clone();
    drop(first);
    let next = pool.lease(layout, || Some(2)).unwrap();
    assert_eq!(*next, 2);
    drop(snapshot);
    assert_eq!(*pool.lease(layout, || panic!("reuse")).unwrap(), 1);
    pool.disable();
    assert!(pool.lease(layout, || panic!("disabled")).is_none());
    assert_eq!(*next, 2);
}

#[test]
fn pool_bounds_memory_and_recovers_after_format_change() {
    let mut pool = Pool::default();
    let big = Layout::new((8192, 4320), [8192, 4352], 10, 104).unwrap();
    let first = pool.lease(big, || Some(())).unwrap();
    assert!(pool.lease(big, || panic!("exceeded budget")).is_none());
    drop(first);
    let small = layout(1280, 720);
    let pending = (0..LIMIT).map(|_| pool.lease(small, || Some(())));
    let all = pending.collect::<Option<Vec<_>>>().unwrap();
    assert!(pool.lease(small, || panic!("full")).is_none());
    drop(all);
    assert!(pool.lease(big, || Some(())).is_some());
}

#[test]
fn unsupported_resource_creation_is_not_retried_per_frame() {
    let mut pool = Pool::<()>::default();
    let size = layout(1280, 720);
    assert!(pool.lease(size, || None).is_none());
    assert!(pool.lease(size, || panic!("unsupported")).is_none());
}

#[derive(Default)]
struct Fake {
    status: i32,
    lost: bool,
    release: i32,
    calls: RefCell<Vec<u64>>,
}

impl Transfer for Fake {
    fn acquire(&self, key: u64) -> i32 {
        self.calls.borrow_mut().push(key);
        self.status
    }

    fn copy(&self) -> bool {
        self.calls.borrow_mut().push(2);
        !self.lost
    }

    fn release(&self, key: u64) -> i32 {
        self.calls.borrow_mut().push(3 + key);
        self.release
    }
}

#[test]
fn producer_changes_key_and_handles_a_skipped_presentation() {
    let gpu = Fake::default();
    let mut key = 0;
    assert!(publish(&mut key, &gpu));
    assert!(publish(&mut key, &gpu));
    assert_eq!(gpu.calls.into_inner(), [0, 2, 4, 1, 2, 4]);
}

#[test]
fn timeouts_abandonment_and_device_loss_never_publish_partial_frames() {
    for status in [258, 128, -1] {
        let gpu = Fake {
            status,
            ..Fake::default()
        };
        let mut key = 0;
        assert!(!publish(&mut key, &gpu));
        assert_eq!(key, 0);
        assert_eq!(gpu.calls.into_inner(), [0]);
    }
    for (lost, release) in [(true, 0), (false, -1)] {
        let gpu = Fake {
            lost,
            release,
            ..Fake::default()
        };
        assert!(!publish(&mut 0, &gpu));
        assert_eq!(gpu.calls.into_inner(), [0, 2, 4]);
    }
}
