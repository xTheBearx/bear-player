//! Size H.264 repair workspaces and keep parallel trials in priority order.

use super::{Bench, Plan, SIZES, index};

/// Maximum picture size in macroblocks during a width search.
pub(super) const ROOM: usize = 36_864;

pub(super) fn widths(deep: bool) -> Vec<usize> {
    if deep {
        return (4..=256).collect();
    }
    let mut widths = Vec::new();
    for size in SIZES {
        let cols = size[0].div_ceil(16);
        if !widths.contains(&cols) {
            widths.push(cols);
        }
    }
    widths
}

/// Quantizers at the start of a slice, usual ones first. `step` is what the
/// slice adds to the value looked for.
pub(super) fn quantizers(step: i32) -> Vec<i32> {
    let mut list: Vec<i32> = (0..=51).map(|v| v - step).collect();
    let usual = |v: &i32| match v {
        26 => 0,
        18..=28 => 1 + (v - 23).abs(),
        _ => 20 + (v - 26).abs(),
    };
    list.retain(|v| (-26..=51).contains(v));
    list.sort_by_key(usual);
    list
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub cols: usize,
    pub transform8: bool,
    pub mbaff: bool,
    pub qp: i32,
}

pub(super) fn options(plan: &Plan, step: i32, deep: bool, fixed: Option<bool>) -> Vec<Shape> {
    // Without arithmetic coding the quantizer does not affect the reading.
    let levels = if plan.cabac {
        quantizers(step)
    } else {
        vec![26]
    };
    let transforms = [plan.cabac, !plan.cabac];
    let tools = transforms
        .into_iter()
        .filter(|t| fixed.is_none_or(|v| v == *t));
    let fields = [false, true]
        .into_iter()
        .take(if plan.frame_only { 1 } else { 2 });
    let mut tries = Vec::new();
    for cols in widths(deep) {
        for transform8 in tools.clone() {
            for mbaff in fields.clone() {
                tries.extend(levels.iter().map(|&qp| Shape {
                    cols,
                    transform8,
                    mbaff,
                    qp,
                }));
            }
        }
    }
    tries
}

/// After the width search the provisional height is already an upper bound.
/// Do not allocate a full 4K picture to measure a small frame.
pub(super) fn area(plan: &Plan) -> Option<usize> {
    index::active()?;
    let n = plan.cols.checked_mul(plan.rows)?;
    (1..=ROOM).contains(&n).then_some(n)
}

fn workers(room: usize, available: usize) -> usize {
    // A full bench takes about 23 MiB. Bench::new rounds up to 256 blocks.
    let limit = 4 * ROOM / room.next_multiple_of(256);
    available.min(limit)
}

pub(super) fn run<T: Send>(
    count: usize,
    room: usize,
    work: impl Fn(&mut Bench, usize) -> T + Sync,
) -> Option<Vec<T>> {
    index::active()?;
    let threads = workers(room, index::threads());
    // An idle worker must not allocate a canvas after cancellation.
    index::share(
        count,
        threads,
        || None,
        |state, i| {
            let bench = state.get_or_insert_with(|| Bench::new(room));
            work(bench, i)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn trials_bound_parallel_storage_without_losing_candidates() {
        assert_eq!(workers(ROOM, 16), 4);
        assert_eq!(workers(ROOM, 1), 1);
        let small = Plan {
            cols: 6,
            rows: 4,
            ..Plan::default()
        };
        assert_eq!(area(&small), Some(24));
        assert_eq!(workers(24, 16), 16);
        let result = run(19, area(&small).unwrap(), |b, i| {
            assert_eq!(b.plane(0, 6, 4).len(), 96 * 64);
            i
        });
        assert_eq!(result, Some((0..19).collect()));
    }

    #[test]
    fn reject_impossible_sizes_before_allocation() {
        let mut p = Plan {
            cols: 256,
            rows: 144,
            ..Plan::default()
        };
        assert_eq!(area(&p), Some(ROOM));
        for rows in [0, 145, usize::MAX] {
            p.rows = rows;
            assert_eq!(area(&p), None);
        }
    }

    #[test]
    fn cancelled_trials_do_not_start_more_work() {
        let cancel = Arc::new(AtomicBool::new(false));
        let result = index::interruptible(cancel.clone(), || {
            cancel.store(true, Ordering::Relaxed);
            let out = run(8, ROOM, |_, _| panic!("cancelled trial ran"));
            assert!(out.is_none());
            Ok(())
        });
        assert!(result.is_err());
        assert!(index::active().is_some());
    }
}

#[test]
fn common_shapes_respect_field_coding_and_explicit_transform_settings() {
    let plan = Plan {
        cabac: false,
        ..Plan::default()
    };
    let frame = options(&plan, 4, false, Some(false));
    assert_eq!(frame.len(), widths(false).len());
    assert!(
        frame
            .iter()
            .all(|s| !s.transform8 && !s.mbaff && s.qp == 26)
    );
    let interlaced = Plan {
        frame_only: false,
        ..plan
    };
    let both = options(&interlaced, 4, false, None);
    assert_eq!(both.len(), frame.len() * 4);
    assert_eq!(both[0], frame[0]);
    assert!(both[1].mbaff && !both[1].transform8);
    assert!(both[2].transform8 && !both[2].mbaff);
}
