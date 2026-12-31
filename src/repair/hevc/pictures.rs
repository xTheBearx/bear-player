//! Refine HEVC split choices, picture reordering, chroma and display area.
use super::*;
/// What only shows in the samples, and in pictures that need others.
pub(super) fn pictures(
    sample: &Sample,
    units: &[Unit],
    mut plan: Plan,
    told: bool,
) -> Option<Plan> {
    let area = plan.size[0] * plan.size[1];
    let parsed = plan.parsed()?;
    let reel = build_reel(sample, units, &parsed);
    for rank in [1, 2] {
        if reel.count(rank) == 0 {
            continue;
        }
        let heads = rated_headers(units, &parsed, rank, &plan);
        let plans = splits(&plan, &heads, told);
        plan = reel.choose(plans, Plan::sets, rank)?;
        index::active()?
    }

    buffer(&mut plan, units)?;
    if told {
        return Some(plan);
    }

    smooth(&reel, plan, units, area)
}

fn build_reel(sample: &Sample, units: &[Unit], parsed: &Parsed) -> Reel {
    let fresh = units.iter().any(|u| u.fresh());
    Reel::new(sample, &Codec::Hevc, |b| {
        let u = Piece::new(b).filter(|u| u.kind < 32)?;
        let (_, kind) = u.count(parsed, 0)?;
        Some((
            2 - kind.min(2),
            u.leads,
            if fresh { u.fresh() } else { u.key() },
        ))
    })
}

fn rated_headers(units: &[Unit], parsed: &Parsed, rank: usize, plan: &Plan) -> Vec<Plan> {
    let rated = |list: Vec<Plan>| {
        let of = |u: &&Unit| u.leads && u.count(parsed, 0).is_some_and(|c| c.1 == 2 - rank);
        let rate = |p: Plan| {
            let v = share(valid(units.iter().filter(of), &p.parsed()?));
            (v > 0.85).then_some((v, p))
        };
        let mut list: Vec<_> = list.into_iter().filter_map(rate).collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0));
        list.into_iter().map(|p| p.1).collect::<Vec<_>>()
    };
    // The slices before may have settled all of it.
    let mut heads = rated(vec![plan.clone()]);
    heads.extend(rated(headers(plan, rank)));
    heads.dedup();
    heads.truncate(48);

    heads
}

fn smooth(reel: &Reel, mut plan: Plan, units: &[Unit], area: usize) -> Option<Plan> {
    plan.chroma = chroma(&plan, units)?;
    let smooth = Plan {
        strong: !plan.strong,
        ..plan.clone()
    };
    plan = reel.smoothest(vec![plan, smooth], Plan::sets, area)?;
    if reel.count(1) + reel.count(2) > 0 {
        let other = Plan {
            constrained: true,
            ..plan.clone()
        };
        plan = reel.smoothest(vec![plan, other], Plan::sets, area)?
    }

    crop(plan, units)
}
fn splits(plan: &Plan, heads: &[Plan], told: bool) -> Vec<Plan> {
    let mut plans = vec![];
    let splits: &[usize] = if told {
        &plan.split[..1]
    } else {
        &[0, 1, 2, 3]
    };
    let modes = [false, true]
        .into_iter()
        .filter(|&amp| !told || amp == plan.amp);
    for head in heads {
        for &n in splits {
            for amp in modes.clone() {
                let split = [n, plan.split[1]];
                plans.push(Plan {
                    split,
                    amp,
                    ..head.clone()
                })
            }
        }
    }

    plans
}
fn buffer(plan: &mut Plan, units: &[Unit]) -> Option<()> {
    // How far pictures are ahead of their display, and what is kept of them.
    let parsed = plan.parsed()?;
    for list in counts(units, &parsed) {
        for (i, v) in list.iter().enumerate() {
            let ahead = list[i.saturating_sub(32)..i]
                .iter()
                .filter(|b| b.0 > v.0)
                .count();
            plan.reorder = plan.reorder.max(ahead.min(15))
        }
    }
    let named = units
        .iter()
        .filter_map(|u| Some(u.header(&parsed, 0)?.named().count()));
    plan.kept = named.max().unwrap_or(0).max(plan.reorder + 1).clamp(1, 15);

    Some(())
}
fn chroma(plan: &Plan, units: &[Unit]) -> Option<[i32; 2]> {
    // The chroma scale and the size that is shown, as for H.264.
    let list: Vec<i32> = (-12..=12).collect();
    let work = |bench: &mut Bench, i: usize| {
        let p = Plan {
            chroma: [list[i]; 2],
            ..plan.clone()
        };
        let parsed = p.parsed()?;
        let mut sum = 0.;
        for u in stills(units) {
            index::active()?;
            let h = u.header(&parsed, 0)?;
            bench.run(u, &h, &parsed);
            if u.leads {
                for c in [1, 2] {
                    let (p, w) = bench.plane(c);
                    sum += measure::edges(p, w)
                }
            }
        }
        Some((list[i], sum))
    };
    let curve = index::share(list.len(), index::threads(), || Bench::new(ROOM), work)?;
    let curve: Vec<_> = curve.into_iter().flatten().collect();

    Some([measure::dip(&curve, 0); 2])
}
fn crop(mut plan: Plan, units: &[Unit]) -> Option<Plan> {
    let mut bench = Bench::new(ROOM);
    let parsed = plan.parsed()?;
    for u in stills(units).into_iter().take(1) {
        let h = u.header(&parsed, 0)?;
        bench.run(u, &h, &parsed);
    }
    let (luma, w) = bench.plane(0);
    let steps = [16, 32, 64]
        .into_iter()
        .filter(|v| plan.size.iter().all(|s| s % v == 0));
    let mut crop = [8]
        .into_iter()
        .chain(steps)
        .flat_map(|s| crops(plan.size, [s; 2]));
    plan.crop = crop
        .find(|&c| measure::padded(luma, w, c))
        .unwrap_or_default();
    Some(plan)
}
