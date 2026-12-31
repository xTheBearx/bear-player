// Find the parameters of HEVC pictures from the pictures alone, in the same
// way as for H.264.
use super::{
    avc::{SIZES, crops},
    guess::{self, Search, Video},
    measure,
    reel::Reel,
    sample::Sample,
};
use crate::{
    demux::Codec,
    hevc::probe::{Bench, Head, Parsed, Piece, Plan},
    index,
};
use std::time::Instant;

mod header;
mod x265;
pub use header::{depth, details};

/// Samples of the largest pictures that are tried.
const ROOM: usize = 4096 * 2304;
/// Plans tried for one slice.
const LIMIT: usize = 60_000;
/// Minimum picture-order score for inferred settings.
const MIN_ORDER: f64 = 0.8;

type Unit = Piece;
fn share((good, count): (usize, usize)) -> f64 {
    if count == 0 {
        1.
    } else {
        good as f64 / count as f64
    }
}
/// Counts of the pictures in decoding order with the kind of their slices. A
/// new list begins where the counts restart.
fn counts(units: &[Unit], parsed: &Parsed) -> Vec<Vec<(i32, usize)>> {
    let mut out: Vec<Vec<(i32, usize)>> = vec![vec![]];
    let mut prev = 0;
    for u in units.iter().filter(|u| u.leads) {
        if u.fresh() {
            out.push(vec![]);
            prev = 0
        }
        let Some((poc, kind)) = u.count(parsed, prev) else {
            continue;
        };
        out.last_mut().unwrap().push((poc, kind));
        if u.counts() {
            prev = poc
        }
    }
    out
}
/// How well counts of pictures with a plan fit together.
fn order(units: &[Unit], parsed: &Parsed) -> f64 {
    let all = units.iter().filter(|u| u.leads).count();
    let mut good = 0;
    let mut odd = false;
    for list in counts(units, parsed) {
        for (i, v) in list.iter().enumerate() {
            let before = &list[i.saturating_sub(40)..i];
            let near = before.last().is_none_or(|b| b.0.abs_diff(v.0) <= 64);
            good += (near && before.iter().all(|b| b.0 != v.0)) as usize;
            odd |= (v.0 - list[0].0) % 2 != 0
        }
    }
    // A bit too many doubles every count.
    good as f64 / all.max(1) as f64 - if odd || all < 3 { 0. } else { 0.5 }
}
/// How many of the slices have a header that is possible.
fn valid<'a>(units: impl Iterator<Item = &'a Unit>, parsed: &Parsed) -> (usize, usize) {
    let (mut good, mut count) = (0, 0);
    for u in units {
        count += 1;
        good += u
            .header(parsed, 0)
            .is_some_and(|h| h.fine && h.count()[0] <= 16) as usize
    }
    (good, count)
}
/// Keep the slice headers and the parameter set IDs they use regularly.
fn candidates(sample: &Sample) -> Option<(Vec<Unit>, Plan)> {
    let units: Vec<Unit> = sample
        .units
        .iter()
        .filter_map(|u| Piece::new(&u.data))
        .filter(|u| u.kind < 32)
        .take(500)
        .collect();
    let mut ids: Vec<usize> = units.iter().map(|u| u.id).collect();
    ids.sort();
    ids.dedup();
    ids.retain(|id| {
        let count = units.iter().filter(|u| u.id == *id).count();
        count * 20 > units.len()
    });
    ids.truncate(8);
    if ids.is_empty() {
        return None;
    }
    let base = Plan {
        ids,
        ..Plan::default()
    };
    Some((units, base))
}

fn done(plan: Plan, origin: &str) -> Option<Video> {
    Some(Video {
        codec: Codec::Hevc,
        sets: plan.sets(),
        fps: None,
        origin: origin.into(),
        inferred: Some(Box::new(plan)),
    })
}

pub fn search(sample: &Sample, notes: &[String], search: &Search) -> Option<Video> {
    let deep = search.deep;
    let (units, base) = candidates(sample)?;
    if let Some(p) = x265::from_notes(sample, &units, &base, notes) {
        return done(p, "using the encoder settings");
    }
    index::active()?;
    (search.report)("Trying settings of HEVC…".into());
    if let Some(p) = apple(sample, &units, &base) {
        return done(p, "with the usual settings of Apple devices");
    }
    index::active()?;
    if let Some(p) = x265::ultrafast(sample, &units, &base, search) {
        return done(p, "with inferred x265 settings");
    }
    index::active()?;
    // Bits of the counts first.
    let mut plans: Vec<(f64, Plan)> = vec![];
    for output in [false, true] {
        for poc_bits in 4..=16 {
            let plan = Plan {
                output,
                poc_bits,
                ..base.clone()
            };
            let score = order(&units, &plan.parsed()?) - output as usize as f64 * 0.05;
            if score > MIN_ORDER {
                plans.push((score, plan))
            }
        }
        index::active()?
    }
    // Then what else the headers of intra slices say.
    let fresh = units.iter().any(|u| u.fresh());
    let whole = |u: &&Unit| u.leads && if fresh { u.fresh() } else { u.key() };
    let mut heads: Vec<(f64, Plan)> = vec![];
    for (score, plan) in plans {
        for n in 0..32 {
            let [sync, sao, across, filter, offset] = [0, 1, 2, 3, 4].map(|b| n >> b & 1 == 0);
            let plan = Plan {
                sync,
                sao,
                across,
                filter: !filter,
                offset: !offset,
                ..plan.clone()
            };
            let parsed = plan.parsed()?;
            let good = share(valid(units.iter().filter(whole), &parsed));
            if good < 0.8 {
                continue;
            }
            let rest = headers(&plan, 1).into_iter().map(|p| {
                let list = units.iter().filter(|u| u.leads && !u.key());
                p.parsed().map_or(0., |p| share(valid(list, &p)))
            });
            let rest = rest.fold(0., f64::max);
            // Every row a part of its own is a strong sign.
            let rows = sync
                && units
                    .iter()
                    .filter(whole)
                    .any(|u| u.header(&parsed, 0).is_some_and(|h| h.rows() > 1));
            let rare = !filter as usize + !offset as usize * 2;
            heads.push((
                score + good + rest + rows as usize as f64 - 0.02 * rare as f64,
                plan,
            ))
        }
        index::active()?
    }
    heads.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut keys: Vec<&Unit> = units.iter().filter(whole).take(8).collect();
    keys.sort_by_key(|u| u.len().abs_diff(100_000));
    type Place = (Vec<u8>, i32, usize, bool);
    let rounds: &[(bool, usize)] = if deep {
        &[(true, 0)]
    } else {
        &[(false, 0), (false, 1)]
    };
    for &(all, k) in rounds {
        let Some(&key) = keys.get(k) else { continue };
        let mut tried: Vec<Place> = vec![];
        for (_, plan) in heads.iter().take(if all { 3 } else { 12 }) {
            let parsed = plan.parsed()?;
            let Some(h) = key.header(&parsed, 0).filter(|h| h.fine) else {
                continue;
            };
            let place = (h.place(), h.qp(), h.rows(), plan.sync);
            if tried.contains(&place) {
                continue;
            }
            tried.push(place);
            if all {
                (search.report)("Trying settings of HEVC, all widths…".into())
            }
            for p in shapes(plan, key, &h, search)? {
                // The same shape with other headers that read this slice alike.
                for (_, other) in heads.iter() {
                    let plan = Plan {
                        output: other.output,
                        poc_bits: other.poc_bits,
                        across: other.across,
                        filter: other.filter,
                        offset: other.offset,
                        ..p.clone()
                    };
                    if other.sao != p.sao || other.sync != p.sync {
                        continue;
                    }
                    if let Some(p) = refine(sample, &units, plan, false) {
                        return done(p, "with guessed settings");
                    }
                    index::active()?;
                    if search.late() {
                        return None;
                    }
                }
            }
        }
    }
    None
}
/// The settings that iPhones and Macs share, as read from recordings of an
/// iPhone 12 mini with 10 bits, an iPhone 15 Pro Max and a Mac.
fn apple(sample: &Sample, units: &[Unit], base: &Plan) -> Option<Plan> {
    let key = units.iter().find(|u| u.leads && u.key())?;
    let mut bench = Bench::new(ROOM);
    for size in SIZES {
        index::active()?;
        let coded = size.map(|v| v.next_multiple_of(16));
        for (depth, qp, chroma) in [(8, 26, [0; 2]), (10, 14, [0, -12])] {
            let plan = Plan {
                size: coded,
                crop: [coded[0] - size[0], coded[1] - size[1]],
                depth,
                ctb: 5,
                split: [1, 0],
                scaling: true,
                hiding: false,
                strong: false,
                poc_bits: 11,
                refs: [2, 1],
                qp,
                qdepth: Some(2),
                chroma,
                // Recordings with 10 bits are HLG.
                colours: (depth == 10).then_some(([9, 18, 9], false)),
                sync: true,
                across: false,
                filter: false,
                ..base.clone()
            };
            let parsed = plan.parsed()?;
            let Some(h) = key.header(&parsed, 0).filter(|h| h.fine) else {
                continue;
            };
            if bench.run(key, &h, &parsed).exact
                && let Some(p) = refine(sample, units, plan, true)
            {
                return Some(p);
            }
        }
    }
    None
}
/// Plans that differ in what slices with references say in their headers,
/// usual ones first.
fn headers(plan: &Plan, rank: usize) -> Vec<Plan> {
    let mut out = vec![];
    let lists: [Vec<Vec<usize>>; 5] = [
        vec![],
        vec![vec![1]],
        vec![vec![1, 2]],
        vec![vec![1, 2, 3, 4]],
        vec![vec![1, 2, 3, 4], vec![1], vec![1, 2], vec![1, 2, 3]],
    ];
    // A slice that does not count its references leaves their number open.
    for refs in [[1, 1], [2, 2], [3, 3], [4, 4], [2, 1], [3, 1], [4, 1]] {
        for sets in &lists {
            for n in 0..16 {
                let [temporal, weighted, init, lists] = [0, 1, 2, 3].map(|b| n >> b & 1 == 1);
                let mut p = Plan {
                    refs,
                    sets: sets.clone(),
                    temporal: !temporal,
                    init,
                    lists,
                    ..plan.clone()
                };
                p.weight[rank - 1] = weighted;
                out.push(p)
            }
        }
    }
    out
}
mod shapes;
use shapes::shapes;
/// Complete a plan that fits one slice, or refuse it. One that the encoder
/// wrote down leaves less open.
fn refine(sample: &Sample, units: &[Unit], plan: Plan, told: bool) -> Option<Plan> {
    let parsed = plan.parsed()?;
    let fresh = units.iter().any(|u| u.fresh());
    let keys = || {
        units
            .iter()
            .filter(|u| if fresh { u.fresh() } else { u.key() })
    };
    let mut bench = Bench::new(ROOM);
    let (mut good, mut count, mut end, mut bytes) = (0, 0, 0, 0);
    let mut lead = 0;
    for u in keys().take(16) {
        index::active()?;
        count += 1;
        let Some(h) = u.header(&parsed, 0).filter(|h| h.fine) else {
            continue;
        };
        if h.lists() != 2 {
            count -= 1;
            continue;
        }
        let o = bench.run(u, &h, &parsed);
        good += o.exact as usize;
        if o.exact {
            end = end.max(h.first_tree_block() + o.done);
            lead = o.all;
            bytes += u.len()
        }
    }
    let few = count / 10 + (count > 2) as usize;
    if good == 0 || count - good > few || end != lead || !told && bytes < 300 {
        return None;
    }
    pictures(sample, units, plan, told)
}
/// What only shows in the samples, and in pictures that need others.
fn pictures(sample: &Sample, units: &[Unit], mut plan: Plan, told: bool) -> Option<Plan> {
    let area = plan.size[0] * plan.size[1];
    let parsed = plan.parsed()?;
    let fresh = units.iter().any(|u| u.fresh());
    let reel = Reel::new(sample, &Codec::Hevc, |b| {
        let u = Piece::new(b).filter(|u| u.kind < 32)?;
        let (_, kind) = u.count(&parsed, 0)?;
        Some((
            2 - kind.min(2),
            u.leads,
            if fresh { u.fresh() } else { u.key() },
        ))
    });
    for rank in [1, 2] {
        if reel.count(rank) == 0 {
            continue;
        }
        let rated = |list: Vec<Plan>| {
            let of = |u: &&Unit| u.leads && u.count(&parsed, 0).is_some_and(|c| c.1 == 2 - rank);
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
        heads.extend(rated(headers(&plan, rank)));
        heads.dedup();
        heads.truncate(48);
        let mut plans = vec![];
        let splits: &[usize] = if told {
            &plan.split[..1]
        } else {
            &[0, 1, 2, 3]
        };
        for head in &heads {
            for &n in splits {
                for amp in [false, true] {
                    if told && amp != plan.amp {
                        continue;
                    }
                    let split = [n, plan.split[1]];
                    plans.push(Plan {
                        split,
                        amp,
                        ..head.clone()
                    })
                }
            }
        }
        plan = reel.choose(plans, Plan::sets, rank)?;
        index::active()?
    }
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
    if told {
        return Some(plan);
    }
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
    plan.chroma = [measure::dip(&curve, 0); 2];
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
/// Slices of the first key pictures that are complete.
fn stills(units: &[Unit]) -> Vec<&Unit> {
    let mut size = 0;
    let keys = units.iter().filter(|u| u.key() && u.leads);
    keys.take_while(|u| {
        let before = size;
        size += u.len();
        before < 1 << 20
    })
    .take(6)
    .collect()
}
