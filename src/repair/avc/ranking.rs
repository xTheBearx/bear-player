//! Rank frame numbering and candidate H.264 headers before decoding any pixels.
use super::*;
fn follows(h: Numbers, previous: Option<Numbers>, plan: &Plan) -> bool {
    if let Some(id) = h.idr {
        let fresh = previous.is_none_or(|last| last.idr != h.idr);
        return h.number == 0 && h.lsb < 2 && id < 1 << 16 && fresh;
    }
    let Some(last) = previous else { return true };
    let second = h.side == 3 - last.side && h.number == last.number;
    let next = (last.number + last.reference as i32) % (1 << plan.frame_bits);
    (h.number == next || second) && nearby(h, last, plan)
}

fn nearby(h: Numbers, last: Numbers, plan: &Plan) -> bool {
    if plan.poc_type != 0 {
        return true;
    }
    let half = 1 << (plan.poc_bits - 1);
    let step = (h.lsb - last.lsb + half).rem_euclid(2 * half) - half;
    step.abs() <= 64 && (step != 0 || h.side != 3) && step != -half
}

/// Share of pictures whose numbers follow each other as they should.
fn order(units: &[Unit], plan: &Plan) -> f64 {
    let (mut good, mut count) = (0, 0);
    let mut last = None;
    for u in units.iter().filter(|u| u.head.first == 0) {
        let h = u.piece.numbers(plan);
        good += follows(h, last, plan) as usize;
        count += 1;
        last = Some(h);
    }
    good as f64 / count.max(1) as f64
}
pub(super) fn orders(units: &[Unit]) -> Option<Vec<(f64, Plan)>> {
    let ids = common_ids(units);
    // Numbers first: how many bits they have and whether fields occur.
    let mut plans: Vec<(f64, Plan)> = vec![];
    for frame_only in [true, false] {
        for frame_bits in 4..=16 {
            let in_order = std::iter::once((2, 4));
            let reordered = (4..=16).map(|bits| (0, bits));
            for (poc_type, poc_bits) in in_order.chain(reordered) {
                let plan = Plan {
                    frame_only,
                    frame_bits,
                    poc_type,
                    poc_bits,
                    ids: ids.clone(),
                    ..Plan::default()
                };
                let score = order(units, &plan);
                plans.extend((score > 0.8).then_some((score, plan)));
            }
        }
        index::active()?
    }

    Some(plans)
}
pub(super) fn rank_headers(
    units: &[Unit],
    plans: Vec<(f64, Plan)>,
    whole: impl Fn(&Head) -> bool + Copy,
) -> Option<Vec<(f64, Plan)>> {
    // Then what else an intra slice says in front of its data.
    let mut heads: Vec<(f64, Plan)> = vec![];
    for (score, plan) in plans {
        index::active()?;
        for n in 0..if plan.poc_type == 0 { 8 } else { 4 } {
            let plan = Plan {
                cabac: n & 1 == 0,
                filter: n & 2 == 0,
                bottom_delta: n & 4 != 0,
                ..plan.clone()
            };
            let good = valid(units, &plan, whole);
            if nearly(good.0, good.1) {
                // Rare settings only if they explain more.
                let odd = !plan.filter as usize + plan.bottom_delta as usize;
                let rest = predictive_headers(units, &plan);
                heads.push((score + share(good) + rest - 0.02 * odd as f64, plan))
            }
        }
    }
    heads.sort_by(|a, b| b.0.total_cmp(&a.0));

    Some(heads)
}

fn predictive_headers(units: &[Unit], plan: &Plan) -> f64 {
    let scores = [(false, 0), (true, 0), (true, 1)].map(|(weighted, bipred)| {
        let plan = Plan {
            weighted,
            bipred,
            ..plan.clone()
        };
        share(valid(units, &plan, |h| !h.kind.intra()))
    });
    scores.into_iter().fold(0., f64::max)
}

#[test]
fn wrap_and_second_fields_do_not_hide_repeated_frames() {
    let plan = Plan::default();
    let frame = Numbers {
        number: 15,
        side: 3,
        idr: None,
        reference: true,
        lsb: 15,
    };
    let wrapped = Numbers {
        number: 0,
        lsb: 0,
        ..frame
    };
    assert!(follows(wrapped, Some(frame), &plan));
    assert!(!follows(frame, Some(frame), &plan));
    let top = Numbers { side: 1, ..frame };
    let bottom = Numbers { side: 2, ..frame };
    assert!(follows(bottom, Some(top), &plan));
    assert!(!follows(top, Some(top), &plan));
}
