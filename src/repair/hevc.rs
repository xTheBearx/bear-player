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

mod pictures;
use pictures::pictures;
pub fn search(sample: &Sample, notes: &[String], search: &Search) -> Option<Video> {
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

    let candidates = Ranked::new(&units, &base)?;
    let found = candidates.find(sample, search)?;
    done(found, "with guessed settings")
}

struct Ranked<'a> {
    units: &'a [Unit],
    keys: Vec<&'a Unit>,
    heads: Vec<(f64, Plan)>,
}

impl<'a> Ranked<'a> {
    fn new(units: &'a [Unit], base: &Plan) -> Option<Self> {
        let plans = orders(units, base)?;
        let fresh = units.iter().any(|u| u.fresh());
        let whole = |u: &&Unit| u.leads && if fresh { u.fresh() } else { u.key() };
        let heads = rank_headers(units, plans, whole)?;
        let mut keys: Vec<&Unit> = units.iter().filter(whole).take(8).collect();
        keys.sort_by_key(|u| u.len().abs_diff(100_000));
        Some(Self { units, keys, heads })
    }

    fn find(&self, sample: &Sample, search: &Search) -> Option<Plan> {
        let (keys, limit) = if search.deep { (1, 3) } else { (2, 12) };
        for &key in self.keys.iter().take(keys) {
            let mut tried = vec![];
            for (_, plan) in self.heads.iter().take(limit) {
                let parsed = plan.parsed()?;
                let Some(h) = key.header(&parsed, 0).filter(|h| h.fine) else {
                    continue;
                };
                let place = (h.place(), h.qp(), h.rows(), plan.sync);
                if tried.contains(&place) {
                    continue;
                }
                tried.push(place);
                if search.deep {
                    (search.report)("Trying settings of HEVC, all widths…".into());
                }
                let fits = shapes(plan, key, &h, search)?;
                if let Some(found) = self.check_shapes(sample, search, fits)? {
                    return Some(found);
                }
            }
        }
        None
    }

    fn check_shapes(
        &self,
        sample: &Sample,
        search: &Search,
        fits: Vec<Plan>,
    ) -> Option<Option<Plan>> {
        for shape in fits {
            // The same shape with other headers that read this slice alike.
            for (_, other) in &self.heads {
                if other.sao != shape.sao || other.sync != shape.sync {
                    continue;
                }
                let plan = apply_header(&shape, other);
                if let Some(p) = refine(sample, self.units, plan, false) {
                    return Some(Some(p));
                }
                index::active()?;
                if search.late() {
                    return None;
                }
            }
        }
        Some(None)
    }
}

fn apply_header(shape: &Plan, other: &Plan) -> Plan {
    Plan {
        output: other.output,
        poc_bits: other.poc_bits,
        across: other.across,
        filter: other.filter,
        offset: other.offset,
        ..shape.clone()
    }
}

fn orders(units: &[Unit], base: &Plan) -> Option<Vec<(f64, Plan)>> {
    // Bits of the counts first.
    let mut plans: Vec<(f64, Plan)> = vec![];
    for output in [false, true] {
        for poc_bits in 4..=16 {
            let plan = Plan {
                output,
                poc_bits,
                ..base.clone()
            };
            let score = order(units, &plan.parsed()?) - output as usize as f64 * 0.05;
            if score > MIN_ORDER {
                plans.push((score, plan))
            }
        }
        index::active()?
    }

    Some(plans)
}
fn rank_headers(
    units: &[Unit],
    plans: Vec<(f64, Plan)>,
    whole: impl Fn(&&Unit) -> bool + Copy,
) -> Option<Vec<(f64, Plan)>> {
    // Then what else the headers of intra slices say.
    let mut heads: Vec<(f64, Plan)> = vec![];
    for (score, plan) in plans {
        for n in 0..32 {
            let candidate = with_tools(&plan, n);
            let parsed = candidate.parsed()?;
            let good = share(valid(units.iter().filter(whole), &parsed));
            if good < 0.8 {
                continue;
            }
            let bonus = header_score(units, whole, &candidate, &parsed);
            heads.push((score + good + bonus.0 + bonus.1 - bonus.2, candidate));
        }
        index::active()?
    }
    heads.sort_by(|a, b| b.0.total_cmp(&a.0));

    Some(heads)
}
fn with_tools(base: &Plan, n: usize) -> Plan {
    let [sync, sao, across, filter, offset] = [0, 1, 2, 3, 4].map(|bit| n >> bit & 1 == 0);
    Plan {
        sync,
        sao,
        across,
        filter: !filter,
        offset: !offset,
        ..base.clone()
    }
}

fn header_score(
    units: &[Unit],
    whole: impl Fn(&&Unit) -> bool,
    plan: &Plan,
    parsed: &Parsed,
) -> (f64, f64, f64) {
    let rest = headers(plan, 1).into_iter().map(|p| {
        let list = units.iter().filter(|u| u.leads && !u.key());
        p.parsed().map_or(0., |p| share(valid(list, &p)))
    });
    // Every row a part of its own is a strong sign.
    let rows = plan.sync
        && units
            .iter()
            .filter(whole)
            .any(|u| u.header(parsed, 0).is_some_and(|h| h.rows() > 1));
    let rare = plan.filter as usize + plan.offset as usize * 2;
    (
        rest.fold(0., f64::max),
        rows as usize as f64,
        0.02 * rare as f64,
    )
}

/// The settings that iPhones and Macs share, as read from recordings of an
/// iPhone 12 mini with 10 bits, an iPhone 15 Pro Max and a Mac.
fn apple(sample: &Sample, units: &[Unit], base: &Plan) -> Option<Plan> {
    let key = units.iter().find(|u| u.leads && u.key())?;
    let mut bench = Bench::new(ROOM);
    for size in SIZES {
        index::active()?;
        for depth in [8, 10] {
            let plan = apple_plan(base, size, depth);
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
fn apple_plan(base: &Plan, size: [usize; 2], depth: usize) -> Plan {
    let coded = size.map(|v| v.next_multiple_of(16));
    let (qp, chroma) = if depth == 10 {
        (14, [0, -12])
    } else {
        (26, [0; 2])
    };
    Plan {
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
    }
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
    let keys = key_slices(units);
    let mut bench = Bench::new(ROOM);
    let (mut good, mut count, mut end, mut bytes) = (0, 0, 0, 0);
    let mut lead = 0;
    for u in keys.take(16) {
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
fn key_slices(units: &[Unit]) -> impl Iterator<Item = &Unit> {
    let fresh = units.iter().any(|u| u.fresh());
    units
        .iter()
        .filter(move |u| if fresh { u.fresh() } else { u.key() })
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

#[test]
fn apple_depth_trials_keep_the_coded_height_and_signal_hlg_only_for_ten_bits() {
    let base = Plan::default();
    for depth in [8, 10] {
        let p = apple_plan(&base, [1920, 1080], depth);
        assert_eq!(p.size, [1920, 1088]);
        assert_eq!(p.crop, [0, 8]);
        assert_eq!(p.depth, depth);
        assert_eq!(p.colours, (depth == 10).then_some(([9, 18, 9], false)));
        assert_eq!(p.qp, if depth == 10 { 14 } else { 26 });
    }
}

#[test]
fn header_search_spans_each_independent_tool_combination_once() {
    let base = Plan::default();
    let choices: std::collections::HashSet<_> = (0..32)
        .map(|i| {
            let p = with_tools(&base, i);
            (p.sync, p.sao, p.across, p.filter, p.offset)
        })
        .collect();
    assert_eq!(choices.len(), 32);
}
