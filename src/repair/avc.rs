// Find the parameters of H.264 pictures from the pictures alone. Headers must
// make sense one after the other, and a slice that is decoded with the right
// parameters ends exactly where its data ends.
use super::{
    guess::{self, Search, Video},
    measure,
    reel::Reel,
    sample::Sample,
};
use crate::{
    avc::probe::{Bench, Head, Numbers, Outcome, Piece, Plan, head},
    demux::Codec,
    index,
};
use std::time::Instant;
/// Sizes of pictures by how common they are.
pub const SIZES: [[usize; 2]; 52] = [
    [1920, 1080],
    [1280, 720],
    [3840, 2160],
    [1080, 1920],
    [720, 1280],
    [2160, 3840],
    [640, 480],
    [640, 360],
    [854, 480],
    [2704, 1520],
    [2560, 1440],
    [1440, 1080],
    [720, 576],
    [720, 480],
    [1920, 1440],
    [4096, 2160],
    [848, 480],
    [960, 540],
    [1024, 576],
    [1280, 960],
    [2704, 2028],
    [4000, 3000],
    [2688, 1512],
    [1440, 1920],
    [480, 640],
    [360, 640],
    [480, 854],
    [540, 960],
    [1440, 2560],
    [1080, 1440],
    [1080, 1080],
    [1920, 1200],
    [1920, 960],
    [1600, 900],
    [1366, 768],
    [1024, 768],
    [800, 600],
    [960, 720],
    [352, 288],
    [320, 240],
    [320, 180],
    [426, 240],
    [640, 368],
    [1792, 828],
    [2532, 1170],
    [2048, 1080],
    [480, 270],
    [480, 272],
    [640, 272],
    [512, 288],
    [768, 432],
    [1280, 544],
];
/// Columns or rows that are not shown, for a size coded in larger steps.
pub fn crops(coded: [usize; 2], steps: [usize; 2]) -> Vec<[usize; 2]> {
    let up = |s: &[usize; 2]| [0, 1].map(|i| s[i].next_multiple_of(steps[i]));
    let fits = SIZES.iter().filter(|s| up(s) == coded && **s != coded);
    fits.map(|s| [coded[0] - s[0], coded[1] - s[1]]).collect()
}
/// What x264 writes about itself.
fn told(notes: &[String]) -> Option<impl Fn(&str) -> Option<f64>> {
    // The longest is the one that is whole.
    let list = notes.iter().filter(|n| n.starts_with("x264"));
    let text = list.max_by_key(|n| n.len())?.clone();
    Some(move |key: &str| {
        let mut words = text.split(' ').filter_map(|w| w.split_once('='));
        let value = words.find(|w| w.0 == key)?.1;
        let end = value.find(|c: char| !c.is_ascii_digit() && c != '-' && c != '.');
        value[..end.unwrap_or(value.len())].parse().ok()
    })
}
struct Unit {
    head: Head,
    piece: Piece,
}
/// Share of pictures whose numbers follow each other as they should.
fn order(units: &[Unit], plan: &Plan) -> f64 {
    let size = 1 << plan.frame_bits;
    let half = 1 << plan.poc_bits >> 1;
    let (mut good, mut count) = (0, 0);
    let mut last: Option<Numbers> = None;
    for u in units.iter().filter(|u| u.head.first == 0) {
        let h = u.piece.numbers(plan);
        count += 1;
        let fine = match (h.idr, last) {
            (Some(id), last) => {
                let fresh = last.is_none_or(|l| l.idr != h.idr);
                h.number == 0 && h.lsb < 2 && id < 1 << 16 && fresh
            }
            (_, None) => true,
            (_, Some(l)) => {
                let second = h.side == 3 - l.side && h.number == l.number;
                let step = (h.lsb - l.lsb + half).rem_euclid(2 * half) - half;
                let near = plan.poc_type != 0
                    || step.abs() <= 64 && (step != 0 || h.side != 3) && step != -half;
                (h.number == (l.number + l.reference as i32) % size || second) && near
            }
        };
        good += fine as usize;
        last = Some(h)
    }
    good as f64 / count.max(1) as f64
}
/// Whether nearly all of so many slices are good. Sound can hold something
/// that only looks like one.
fn nearly(good: usize, count: usize) -> bool {
    count - good <= count / 10 + (count > 1) as usize && good > 0
}
/// How many slices of the given kinds have a header that is possible, and how
/// many there are.
fn valid(units: &[Unit], plan: &Plan, test: impl Fn(&Head) -> bool) -> (usize, usize) {
    let Some((sps, pps)) = plan.parsed() else {
        return (0, 1);
    };
    let (mut good, mut count) = (0, 0);
    for u in units.iter().filter(|u| test(&u.head)) {
        count += 1;
        good += u.piece.header(&sps, &pps).is_some_and(|h| h.aligned) as usize
    }
    (good, count)
}
fn share((good, count): (usize, usize)) -> f64 {
    if count == 0 {
        1.
    } else {
        good as f64 / count as f64
    }
}
pub fn search(sample: &Sample, notes: &[String], search: &Search) -> Option<Video> {
    let deep = search.deep;
    let units: Vec<Unit> = sample
        .units
        .iter()
        .filter_map(|u| {
            Some(Unit {
                head: head(&u.data)?,
                piece: Piece::new(&u.data),
            })
        })
        .take(500)
        .collect();
    let told = told(notes);
    let say = |key: &str| told.as_ref().and_then(|t| t(key));
    let mut ids: Vec<usize> = units.iter().map(|u| u.head.id).collect();
    ids.sort();
    // Units that only look like slices are rare.
    let often = |id: &usize| units.iter().filter(|u| u.head.id == *id).count() * 20 > units.len();
    ids.retain(often);
    ids.dedup();
    ids.truncate(8);
    // Numbers first: how many bits they have and whether fields occur.
    let mut plans: Vec<(f64, Plan)> = vec![];
    for frame_only in [true, false] {
        for frame_bits in 4..=16 {
            for poc in [2].into_iter().chain(4..=16) {
                let plan = Plan {
                    frame_only,
                    frame_bits,
                    poc_type: if poc == 2 { 2 } else { 0 },
                    poc_bits: poc.max(4),
                    ids: ids.clone(),
                    ..Plan::default()
                };
                let score = order(&units, &plan);
                if score > 0.8 {
                    plans.push((score, plan))
                }
            }
        }
        index::active()?
    }
    // Then what else an intra slice says in front of its data.
    let fresh = units.iter().any(|u| u.head.idr);
    let whole = |h: &Head| if fresh { h.idr } else { h.kind.intra() };
    let mut heads: Vec<(f64, Plan)> = vec![];
    for (score, plan) in plans {
        for n in 0..if plan.poc_type == 0 { 8 } else { 4 } {
            let plan = Plan {
                cabac: n & 1 == 0,
                filter: n & 2 == 0,
                bottom_delta: n & 4 != 0,
                ..plan.clone()
            };
            let good = valid(&units, &plan, whole);
            if nearly(good.0, good.1) {
                // Rare settings only if they explain more.
                let odd = !plan.filter as usize + plan.bottom_delta as usize;
                let rest = [(false, 0), (true, 0), (true, 1)].map(|(weighted, bipred)| {
                    let plan = Plan {
                        weighted,
                        bipred,
                        ..plan.clone()
                    };
                    share(valid(&units, &plan, |h| !h.kind.intra()))
                });
                let rest = rest.into_iter().fold(0., f64::max);
                heads.push((score + share(good) + rest - 0.02 * odd as f64, plan))
            }
        }
    }
    heads.sort_by(|a, b| b.0.total_cmp(&a.0));
    let fixed = say("cabac");
    heads.retain(|h| fixed.is_none_or(|v| (v != 0.) == h.1.cabac));
    index::active()?;
    // Large intra slices prove most. The first one tells the width.
    let mut keys: Vec<&Unit> = units.iter().filter(|u| whole(&u.head)).take(8).collect();
    keys.sort_by_key(|u| std::cmp::Reverse(u.piece.len().min(200_000)));
    type Place = (usize, i32, bool, bool);
    let mut tried: Vec<(Place, Vec<Plan>)> = vec![];
    let rounds: &[(bool, usize)] = if deep {
        &[(true, 0)]
    } else {
        &[(false, 0), (false, 1)]
    };
    for &(all, k) in rounds {
        let Some(&key) = keys.get(k) else { continue };
        tried.clear();
        for (_, plan) in heads.iter().take(if all { 8 } else { 40 }) {
            // Plans that read this slice in the same way.
            let (sps, pps) = plan.parsed()?;
            let Some(h) = key.piece.header(&sps, &pps).filter(|h| h.aligned) else {
                continue;
            };
            let step = h.header.qp - pps.qp;
            let place = (h.place, step, plan.cabac, plan.frame_only);
            (search.report)(format!(
                "Trying settings of H.264{}…",
                if all { ", all widths" } else { "" }
            ));
            let fits = match tried.iter().find(|t| t.0 == place) {
                Some(t) => t.1.clone(),
                None => {
                    let list = shapes(plan, key, step, search, &say)?;
                    tried.push((place, list.clone()));
                    list
                }
            };
            for p in fits {
                let plan = Plan {
                    cols: p.cols,
                    rows: p.rows,
                    transform8: p.transform8,
                    mbaff: p.mbaff,
                    qp: p.qp,
                    ..plan.clone()
                };
                if let Some(p) = refine(sample, &units, whole, plan, &say) {
                    let from = if told.is_some() {
                        "using what the encoder wrote about its settings"
                    } else {
                        "with guessed settings, so colours may be slightly off"
                    };
                    return Some(Video {
                        codec: Codec::Avc,
                        sets: p.sets(),
                        fps: None,
                        origin: from.into(),
                    });
                }
                index::active()?;
                if search.late() {
                    return None;
                }
            }
        }
    }
    None
}
/// Quantizers at the start of a slice, usual ones first. `step` is what the
/// slice adds to the value looked for.
fn quantizers(step: i32) -> Vec<i32> {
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
/// Sizes and coding tools with which a slice ends exactly.
fn shapes(
    plan: &Plan,
    key: &Unit,
    step: i32,
    search: &Search,
    say: &dyn Fn(&str) -> Option<f64>,
) -> Option<Vec<Plan>> {
    let all = search.deep;
    let mut widths: Vec<usize> = vec![];
    if all {
        widths.extend(4..=256)
    } else {
        for s in SIZES {
            let cols = s[0].div_ceil(16);
            if !widths.contains(&cols) {
                widths.push(cols)
            }
        }
    }
    // Without arithmetic coding the quantizer does not affect the reading.
    let levels = if plan.cabac {
        quantizers(step)
    } else {
        vec![26]
    };
    let mut tries = vec![];
    for &cols in &widths {
        // Without that coding both can fit as long as no slice uses it.
        for transform8 in [plan.cabac, !plan.cabac] {
            if say("8x8dct").is_some_and(|v| (v != 0.) != transform8) {
                continue;
            }
            for mbaff in [false, true] {
                if mbaff && plan.frame_only {
                    continue;
                }
                for &qp in &levels {
                    tries.push((cols, transform8, mbaff, qp))
                }
            }
        }
    }
    const ROOM: usize = 36864;
    let begin = Instant::now();
    let work = |bench: &mut Bench, i: usize| -> Option<Plan> {
        if search.late() || all && begin.elapsed().as_secs() > guess::PATIENCE / 4 {
            return None;
        }
        let (cols, transform8, mbaff, qp) = tries[i];
        let plan = Plan {
            cols,
            rows: (ROOM / cols).min(256) & !1,
            transform8,
            mbaff,
            qp,
            ..plan.clone()
        };
        let (sps, pps) = plan.parsed()?;
        let h = key.piece.header(&sps, &pps)?.header;
        let o = bench.run(&key.piece, &h, &sps, &pps);
        (o.exact && o.done > 8).then_some(plan)
    };
    let found = index::share(tries.len(), index::threads(), || Bench::new(ROOM), work)?;
    Some(found.into_iter().flatten().collect())
}
/// Complete a plan that fits one slice, or refuse it.
fn refine(
    sample: &Sample,
    units: &[Unit],
    test: impl Fn(&Head) -> bool,
    mut plan: Plan,
    say: &dyn Fn(&str) -> Option<f64>,
) -> Option<Plan> {
    // The slices of a picture add up to its height.
    let mut bench = Bench::new(36864);
    let (sps, pps) = plan.parsed()?;
    let run = |bench: &mut Bench, u: &Unit| -> Option<Outcome> {
        let h = u.piece.header(&sps, &pps)?.header;
        Some(bench.run(&u.piece, &h, &sps, &pps))
    };
    let (mut good, mut count) = (0, 0);
    let mut end = 0;
    let mut field = false;
    for u in units.iter().filter(|u| test(&u.head)).take(24) {
        index::active()?;
        let Some(o) = run(&mut bench, u) else {
            count += 1;
            continue;
        };
        count += 1;
        good += o.exact as usize;
        if o.exact {
            let first = o.first << plan.mbaff as usize;
            end = end.max(first + o.done);
            field |= u.piece.header(&sps, &pps)?.header.field()
        }
    }
    let twice = 1 + field as usize;
    let rows = end / plan.cols * twice;
    if !nearly(good, count) || end % plan.cols != 0 || !(2..=256).contains(&rows) {
        return None;
    }
    // Unlikely shapes need more than one witness.
    if good < 2 && !(plan.cols < rows * 4 && rows < plan.cols * 4) {
        return None;
    }
    plan.rows = rows;
    pictures(sample, units, test, plan, say)
}

/// Slices of the first key pictures, one list for each picture.
fn stills(units: &[Unit]) -> Vec<Vec<&Unit>> {
    let mut out: Vec<Vec<&Unit>> = vec![];
    let mut open = false;
    for u in units {
        if u.head.first == 0 {
            open = u.head.kind.intra();
            if open {
                out.push(vec![])
            }
        }
        if let Some(p) = out.last_mut()
            && open
            && u.head.kind.intra()
        {
            p.push(u)
        }
    }
    let size: usize = out.iter().flatten().map(|u| u.piece.len()).sum();
    out.truncate((3 << 20) / size.max(1 << 19) / 2 + 1);
    out
}
/// Decode the first key pictures and sum up what `test` says about them.
fn seams(
    bench: &mut Bench,
    units: &[Unit],
    plan: &Plan,
    test: impl Fn(&Bench) -> f64,
) -> Option<f64> {
    let (sps, pps) = plan.parsed()?;
    let mut sum = 0.;
    for p in stills(units) {
        index::active()?;
        for u in p {
            let h = u.piece.header(&sps, &pps)?.header;
            bench.run(&u.piece, &h, &sps, &pps);
        }
        sum += test(bench)
    }
    Some(sum)
}
/// What only shows in the samples, and in pictures that need others.
fn pictures(
    sample: &Sample,
    units: &[Unit],
    whole: impl Fn(&Head) -> bool,
    mut plan: Plan,
    say: &dyn Fn(&str) -> Option<f64>,
) -> Option<Plan> {
    let refs = say("ref").map(|v| (v as usize).clamp(1, 16));
    // Marks of x264, which other encoders do not combine.
    let own = plan.qp != 26 || refs.is_some();
    let reel = Reel::new(sample, &Codec::Avc, |b| {
        head(b).map(|h| (h.rank(), h.first == 0, whole(&h)))
    });
    if reel.count(1) > 0 {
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
        plan = reel.choose(plans, Plan::sets, 1)?;
        index::active()?
    }
    if reel.count(2) > 0 {
        // The slices before may all have had a number of their own.
        let mut plans = vec![];
        for first in [plan.active[0]].into_iter().chain(1..=6) {
            for second in 1..=4 {
                for (bipred, direct8) in [(0, true), (1, true), (0, false), (1, false)] {
                    if direct8 || plan.frame_only {
                        plans.push(Plan {
                            bipred,
                            direct8,
                            active: [first, second],
                            ..plan.clone()
                        })
                    }
                }
            }
        }
        plans.retain(|p| share(valid(units, p, |h| h.rank() == 2)) > 0.85);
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
    let used = used.max().unwrap_or(1);
    let order = delay(&good, &plan);
    plan.refs = refs.unwrap_or(used).max(used).max(order + 1);
    plan.reorder = order;
    let layered = say("b_pyramid") != Some(0.);
    if order > 0 && layered {
        plan.refs = plan.refs.max(4)
    }
    plan.refs = plan.refs.min(16);
    let size = plan.cols * plan.rows * 256;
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
    if refs.is_none() && reel.count(2) + reel.count(1) > 0 {
        plan = reel.smoothest(lists(&plan, &[1, 2, 3, 4, 5, 6, 8, 16]), Plan::sets, size)?
    }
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
    let curve = |plans: Vec<(i32, Plan)>, test: &(dyn Fn(&Bench) -> f64 + Sync)| {
        let work = |bench: &mut Bench, i: usize| {
            let (v, p) = &plans[i];
            Some((*v, seams(bench, units, p, test)?))
        };
        let list = index::share(plans.len(), index::threads(), || Bench::new(36864), work)?;
        Some(list.into_iter().flatten().collect::<Vec<_>>())
    };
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
            let list = curve(list.collect(), &|b| {
                measure::clipped(b.plane(0, cols, rows))
            })?;
            let limit = |v: &&(i32, f64)| v.1 < if v.0 == usual { 8e-3 } else { 4e-3 };
            plan.qp = list.iter().rev().find(limit).map_or(usual, |v| v.0)
        }
    }
    let told = say("chroma_qp_offset").map(|v| v as i32);
    plan.chroma = match told {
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
            measure::dip(&curve(list.collect(), &edges)?, 0)
        }
    };
    // Lines behind the last ones shown repeat them.
    let mut bench = Bench::new(36864);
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
