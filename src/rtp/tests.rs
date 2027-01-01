//! RTP packet reorder, wraparound and timeout regressions.

use super::*;

#[test]
fn reorder_wrap_duplicate_timeout_and_capacity() {
    let mut q = Reorder::default();
    let now = Instant::now();
    q.push(1, vec![1], now);
    q.push(1, vec![9], now);
    assert_eq!(q.ready(65535, now), None);
    q.push(0, vec![0], now);
    assert_eq!(q.ready(65535, now), Some(vec![0]));
    assert_eq!(q.ready(0, now), Some(vec![1]));
    assert!(q.pending.is_empty());
    q.push(5, vec![5], now);
    q.push(3, vec![3], now + GAP_WAIT / 2);
    assert_eq!(q.ready(1, now + GAP_WAIT), Some(vec![3]));
    assert_eq!(q.ready(3, now + GAP_WAIT), Some(vec![5]));
    for i in 0..MAX_PENDING {
        q.push(10 + i as u16, vec![i as u8], now);
    }
    assert_eq!(q.ready(5, now), Some(vec![0]));
}
