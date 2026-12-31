//! Refine reference counts, weighting, quantizers and crop from decoded AVC pictures.
use super::*;
/// What only shows in the samples, and in pictures that need others.
pub(super) fn pictures(evidence: &Evidence<'_>, mut plan: Plan) -> Option<Plan> {
    let Evidence {
        sample, units, say, ..
    } = *evidence;
    let refs = say("ref").map(|v| (v as usize).clamp(1, 16));
    let reel = supported_pictures(sample, &plan.ids, |h| evidence.whole(h));
    plan = prediction(evidence, &reel, plan, refs)?;
    let (used, order) = references(&mut plan, units, refs, say("b_pyramid") != Some(0.))?;
    let room = trials::area(&plan)?;
    let size = room * 256;
    if refs.is_none() && reel.count(2) + reel.count(1) > 0 {
        let plans = alternatives(&plan, used, order);
        plan = reel.smoothest(plans, Plan::sets, size)?;
    }
    plan = smoothest(&reel, plan, size, say)?;
    quantization(&mut plan, units, room, say)?;
    crop(plan, units, room)
}

fn prediction(
    evidence: &Evidence<'_>,
    reel: &Reel,
    mut plan: Plan,
    refs: Option<usize>,
) -> Option<Plan> {
    let Evidence { units, say, .. } = *evidence;
    // Marks of x264, which other encoders do not combine.
    let own = plan.qp != 26 || refs.is_some();
    if reel.count(1) > 0 {
        let plans = forward(&plan, units, refs, own);
        plan = reel.choose(plans, Plan::sets, 1)?;
        index::active()?
    }
    if reel.count(2) > 0 {
        let plans = bidirectional(&plan, units);
        plan = reel.choose(plans, Plan::sets, 2)?;
        // Weights that follow from the distances leave no trace.
        let implied = say("weightb").map_or(own || plan.weighted, |v| v != 0.);
        if plan.bipred == 0 && implied {
            plan.bipred = 2
        }
        index::active()?
    }
    if say("constrained_intra") == Some(1.) {
        plan.constrained = true
    }

    Some(plan)
}

fn smoothest(
    reel: &Reel,
    mut plan: Plan,
    size: usize,
    say: &dyn Fn(&str) -> Option<f64>,
) -> Option<Plan> {
    if plan.bipred != 1 && reel.count(2) > 0 && say("weightb").is_none() {
        let other = Plan {
            bipred: 2 - plan.bipred,
            ..plan.clone()
        };
        plan = reel.smoothest(vec![plan, other], Plan::sets, size)?
    }
    if say("constrained_intra").is_none() && reel.count(1) > 0 {
        let other = Plan {
            constrained: true,
            ..plan.clone()
        };
        plan = reel.smoothest(vec![plan, other], Plan::sets, size)?
    }

    Some(plan)
}
fn forward(plan: &Plan, units: &[Unit], refs: Option<usize>, own: bool) -> Vec<Plan> {
    let mut plans = vec![];
    for n in refs.into_iter().chain(1..=16) {
        for weighted in [own, !own] {
            let active = [n, plan.active[1]];
            plans.push(Plan {
                weighted,
                active,
                ..plan.clone()
            })
        }
    }
    plans.retain(|p| share(valid(units, p, |h| h.rank() == 1)) > 0.85);

    plans
}
fn bidirectional(plan: &Plan, units: &[Unit]) -> Vec<Plan> {
    // The slices before may all have had a number of their own.
    let mut plans = vec![];
    let modes = [(0, true), (1, true), (0, false), (1, false)];
    let count = if plan.frame_only { 4 } else { 2 };
    for first in [plan.active[0]].into_iter().chain(1..=6) {
        for second in 1..=4 {
            for &(bipred, direct8) in &modes[..count] {
                plans.push(Plan {
                    bipred,
                    direct8,
                    active: [first, second],
                    ..plan.clone()
                })
            }
        }
    }
    plans.retain(|p| share(valid(units, p, |h| h.rank() == 2)) > 0.85);

    plans
}
fn references(
    plan: &mut Plan,
    units: &[Unit],
    refs: Option<usize>,
    layered: bool,
) -> Option<(usize, usize)> {
    let (good, used) = consistent_headers(plan, units)?;
    let order = delay(&good, plan);
    plan.refs = refs.unwrap_or(used).max(used).max(order + 1);
    plan.reorder = order;
    if order > 0 && layered {
        plan.refs = plan.refs.max(4)
    }
    plan.refs = plan.refs.min(16);

    Some((used, order))
}
fn consistent_headers<'a>(plan: &mut Plan, units: &'a [Unit]) -> Option<(Vec<&'a Unit>, usize)> {
    // What remains without a good header is no slice.
    let (sps, pps) = plan.parsed()?;
    let fine = |u: &&Unit| u.piece.header(&sps, &pps).is_some_and(|h| h.aligned);
    let count = |list: &[&Unit], id: usize| list.iter().filter(|u| u.head.id == id).count();
    let every: Vec<&Unit> = units.iter().collect();
    let good: Vec<&Unit> = units.iter().filter(fine).collect();
    let most = plan.ids.iter().map(|&i| count(&good, i)).max()?;
    plan.ids.retain(|&i| {
        let n = count(&good, i);
        n == most || n * 10 > count(&every, i) * 7 && n * 50 > most
    });
    // Encoders keep as many references as their slices use, or more.
    let good: Vec<&Unit> = good
        .into_iter()
        .filter(|u| plan.ids.contains(&u.head.id))
        .collect();
    let used = good.iter().filter_map(|u| {
        let h = u.piece.header(&sps, &pps)?.header;
        Some(h.active[0].div_ceil(1 + h.field() as usize))
    });
    let active = used.max().unwrap_or(1);
    Some((good, active))
}
fn alternatives(plan: &Plan, used: usize, order: usize) -> Vec<Plan> {
    let lists = |plan: &Plan, list: &[usize]| {
        let list = list
            .iter()
            .filter(|&&n| n > order && n >= used && n != plan.refs);
        let others = list.map(|&n| Plan {
            refs: n,
            ..plan.clone()
        });
        [plan.clone()].into_iter().chain(others).collect::<Vec<_>>()
    };

    lists(plan, &[1, 2, 3, 4, 5, 6, 8, 16])
}
fn quantization(
    plan: &mut Plan,
    units: &[Unit],
    room: usize,
    say: &dyn Fn(&str) -> Option<f64>,
) -> Option<()> {
    let [cols, rows] = [plan.cols, plan.rows];
    if !plan.cabac {
        // Another quantizer changes the contrast as a whole. Nothing tells the
        // right one except that too much of it exceeds the range.
        let usual = if plan.weighted || plan.transform8 {
            23
        } else {
            26
        };
        let told = say("qp").or(say("crf")).map(|v| v as i32);
        plan.qp = told.unwrap_or(usual);
        if told.is_none() {
            let list = (12..=usual).map(|qp| (qp, Plan { qp, ..plan.clone() }));
            let list = curve(units, room, list.collect(), &|b| {
                measure::clipped(b.plane(0, cols, rows))
            })?;
            let limit = |v: &&(i32, f64)| v.1 < if v.0 == usual { 8e-3 } else { 4e-3 };
            plan.qp = list.iter().rev().find(limit).map_or(usual, |v| v.0)
        }
    }

    plan.chroma = chroma(plan, units, room, say("chroma_qp_offset").map(|v| v as i32))?;
    Some(())
}
fn chroma(plan: &Plan, units: &[Unit], room: usize, told: Option<i32>) -> Option<i32> {
    let [cols, rows] = [plan.cols, plan.rows];
    Some(match told {
        Some(v) => v.clamp(-12, 12),
        None => {
            // Rounding fits best at the right scale.
            let list = (-12..=12).map(|v| {
                (
                    v,
                    Plan {
                        chroma: v,
                        ..plan.clone()
                    },
                )
            });
            let edges = |b: &Bench| {
                let side = |i| measure::edges(b.plane(i, cols, rows), cols * 8);
                side(1) + side(2)
            };
            measure::dip(&curve(units, room, list.collect(), &edges)?, 0)
        }
    })
}
fn crop(mut plan: Plan, units: &[Unit], room: usize) -> Option<Plan> {
    let [cols, rows] = [plan.cols, plan.rows];
    // Lines behind the last ones shown repeat them.
    index::active()?;
    let mut bench = Bench::new(room);
    seams(&mut bench, units, &plan, |_| 0.);
    let steps = [16, if plan.frame_only { 16 } else { 32 }];
    let crops = crops([plan.cols * 16, plan.rows * 16], steps);
    let shown = bench.plane(0, cols, rows);
    let wide = cols * 16;
    // Both fields are filled up on their own.
    let field: Vec<_> = shown
        .chunks(2 * wide)
        .flat_map(|l| &l[..wide])
        .copied()
        .collect();
    let fits = |[right, bottom]: &&[usize; 2]| {
        measure::padded(shown, wide, [*right, *bottom])
            || !plan.frame_only && measure::padded(&field, wide, [*right, bottom / 2])
    };
    // Cameras may leave something else in the lines behind the 1080th.
    let usual = |c: &&[usize; 2]| rows == 68 && **c == [0, 8];
    let crop = crops.iter().find(fits).or(crops.iter().find(usual));
    plan.crop = crop.copied().unwrap_or_default();
    Some(plan)
}
/// How many pictures are decoded ahead of one that is shown before them.
fn delay(units: &[&Unit], plan: &Plan) -> usize {
    if plan.poc_type != 0 {
        return 0;
    }
    picture_delay(units, plan)
}

fn picture_delay(units: &[&Unit], plan: &Plan) -> usize {
    let half = 1 << plan.poc_bits >> 1;
    let (mut base, mut last) = (0, 0);
    let mut orders: Vec<i32> = vec![];
    let mut most = 0;
    for u in units.iter().filter(|u| u.head.first == 0) {
        let h = u.piece.numbers(plan);
        if h.idr.is_some() {
            orders.clear();
            (base, last) = (0, 0)
        }
        if h.side == 2 {
            continue;
        }
        let step = (h.lsb - last + half).rem_euclid(2 * half) - half;
        if step.abs() > 64 {
            continue;
        }
        let order = base + step;
        if h.reference {
            (base, last) = (order, h.lsb)
        }
        most = most.max(orders.iter().filter(|v| **v > order).count());
        orders.push(order);
        if orders.len() > 32 {
            orders.remove(0);
        }
    }
    most
}

/// Interleaved audio occasionally looks like a length-prefixed slice. A
/// picture outside the candidate's parameter sets cannot validate its tools.
fn supported_pictures(sample: &Sample, ids: &[usize], whole: impl Fn(&Head) -> bool) -> Reel {
    Reel::new(sample, &Codec::Avc, |b| {
        let h = head(b)?;
        ids.contains(&h.id)
            .then(|| (h.rank(), h.first == 0, whole(&h)))
    })
}

#[test]
fn stray_slice_cannot_require_b_prediction_from_an_unrelated_parameter_set() {
    // Slice prefixes for an IDR, a P picture, and a B lookalike with PPS 2.
    let packets = [vec![0x65, 0xb8], vec![0x61, 0xe0], vec![0x01, 0xa7]];
    let sample = Sample::of(&Codec::Avc, packets.into_iter());
    let count = |ids: &[usize]| {
        let reel = supported_pictures(&sample, ids, |h| h.idr);
        [0, 1, 2].map(|rank| reel.count(rank))
    };
    assert_eq!(count(&[0]), [1, 1, 0]);
    assert_eq!(count(&[0, 2]), [1, 1, 1]);
}
