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
/// Samples of the largest pictures that are tried.
const ROOM: usize = 4096 * 2304;
/// Plans tried for one slice.
const LIMIT: usize = 60_000;
/// What x265 writes about itself: words that stand alone or have a value.
struct Told(Vec<String>);
impl Told {
    fn new(notes: &[String]) -> Option<Self> {
        let list = notes.iter().filter(|n| n.starts_with("x265"));
        let text = list.max_by_key(|n| n.len())?;
        Some(Self(text.split(' ').map(str::to_owned).collect()))
    }
    fn on(&self, key: &str) -> bool {
        self.0.iter().any(|w| w == key)
    }
    fn text(&self, key: &str) -> Option<&str> {
        let mut words = self.0.iter().filter_map(|w| w.split_once('='));
        words.find(|w| w.0 == key).map(|w| w.1)
    }
    fn number(&self, key: &str) -> Option<usize> {
        self.text(key)?.parse().ok()
    }
    /// The plan that these words describe.
    fn plan(&self) -> Option<Plan> {
        let (w, h) = self.text("input-res")?.split_once('x')?;
        let size: [usize; 2] = [w.parse().ok()?, h.parse().ok()?];
        let log = |key| {
            self.number(key)
                .filter(|v| v.is_power_of_two())
                .map(|v| v.ilog2() as usize)
        };
        let min = log("min-cu-size")?.clamp(3, 6);
        let ctb = log("ctu")?.clamp(4, 6).max(min);
        let coded = size.map(|v| v.next_multiple_of(1 << min));
        let split = |key| Some(self.number(key)?.clamp(1, 4) - 1);
        let signed = |key| self.text(key)?.parse::<i32>().ok();
        let chroma = [signed("cbqpoffs"), signed("crqpoffs")];
        let strength = self.text("deblock").and_then(|v| {
            // Transform coefficients first, unlike in the parameter sets.
            let (tc, beta) = v.split_once(':')?;
            Some([beta.parse().ok()?, tc.parse().ok()?])
        });
        Some(Plan {
            size: coded,
            crop: [coded[0] - size[0], coded[1] - size[1]],
            depth: self.number("bitdepth")?.clamp(8, 12),
            ctb,
            min,
            transform: log("max-tu-size")?.clamp(2, 5).min(ctb),
            split: [split("tu-inter-depth")?, split("tu-intra-depth")?],
            amp: self.on("amp"),
            sao: self.on("sao"),
            temporal: self.on("temporal-mvp"),
            strong: self.on("strong-intra-smoothing"),
            constrained: self.on("constrained-intra"),
            skip: self.on("tskip"),
            hiding: self.on("signhide"),
            qdepth: log("qg-size").map(|v| ctb.saturating_sub(v)),
            chroma: chroma.map(|v| v.unwrap_or(0).clamp(-12, 12)),
            weight: [self.on("weightp"), self.on("weightb")],
            sync: self.on("wpp"),
            deblock: strength
                .filter(|_| !self.on("no-deblock"))
                .or((!self.on("no-deblock")).then_some([0; 2])),
            ..Plan::default()
        })
    }
}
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
pub fn search(sample: &Sample, notes: &[String], search: &Search) -> Option<Video> {
    let deep = search.deep;
    let mut units: Vec<Unit> = sample
        .units
        .iter()
        .filter_map(|u| Piece::new(&u.data))
        .collect();
    units.retain(|u| u.kind < 32);
    units.truncate(500);
    let mut ids: Vec<usize> = units.iter().map(|u| u.id).collect();
    ids.sort();
    let often = |id: &usize| units.iter().filter(|u| u.id == *id).count() * 20 > units.len();
    ids.retain(often);
    ids.dedup();
    ids.truncate(8);
    let base = Plan {
        ids,
        ..Plan::default()
    };
    let done = |plan: Plan, origin: &str| {
        Some(Video {
            codec: Codec::Hevc,
            sets: plan.sets(),
            fps: None,
            origin: origin.into(),
        })
    };
    let told = Told::new(notes);
    if let Some(told) = &told
        && let Some(plan) = told.plan()
    {
        let plan = Plan {
            ids: base.ids.clone(),
            poc_bits: told.number("log2-max-poc-lsb").unwrap_or(8).clamp(4, 16),
            refs: [1; 2],
            ..plan
        };
        if let Some(p) = refine(sample, &units, plan, true) {
            return done(p, "using what the encoder wrote about its settings");
        }
        index::active()?
    }
    (search.report)("Trying settings of HEVC…".into());
    if let Some(p) = apple(sample, &units, &base) {
        return done(p, "with the usual settings of Apple devices");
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
            if score > 0.8 {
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
                        return done(p, "with guessed settings, so colours may be slightly off");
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
                colours: (depth == 10).then_some([9, 18, 9]),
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
/// A value of each factor with how unusual it is.
type Choices<T> = Vec<(f64, T)>;
/// Sizes and coding tools with which a slice ends exactly.
fn shapes(plan: &Plan, key: &Unit, head: &Head, search: &Search) -> Option<Vec<Plan>> {
    let all = search.deep;
    let rows = head.rows();
    let mut blocks: Choices<[usize; 3]> = vec![];
    for (i, ctb) in [6, 5, 4].into_iter().enumerate() {
        for min in 3..=ctb.min(5) {
            for transform in (2..=5.min(ctb)).rev() {
                let odd = (min - 3) * 3 + (5.min(ctb) - transform) * 2;
                blocks.push((i as f64 + odd as f64, [ctb, min, transform]))
            }
        }
    }
    let splits = [(0., 0), (1., 1), (1.5, 2), (3., 3)];
    let flags = [
        (0., [true, false]),
        (0.5, [false, false]),
        (1., [true, true]),
        (1.5, [false, true]),
    ];
    let groups = [
        (0., None),
        (0., Some(1)),
        (0.5, Some(0)),
        (1.5, Some(2)),
        (2., Some(3)),
    ];
    let depths: &[(f64, usize)] = if plan.sao {
        &[(0., 8), (1., 10)]
    } else {
        &[(0., 8)]
    };
    // What the slice adds to the usual value tells little if it is nothing.
    let step = head.qp() - plan.qp;
    let first = if step == 0 { 22 } else { 26 };
    let mut levels: Choices<i32> = vec![];
    for qp in 0..=51 {
        let far = (qp - step - first).abs();
        let cost = if qp - step == 26 {
            0.
        } else {
            1. + far as f64 * 0.15
        };
        if (-26..=25).contains(&(qp - step - 26)) {
            levels.push((cost, qp - step))
        }
    }
    let mut sizes: Choices<[usize; 2]> = vec![];
    if !all {
        for (i, s) in SIZES.iter().enumerate() {
            for step in [8, 16, 32, 64] {
                let size = s.map(|v| v.next_multiple_of(step));
                if sizes.iter().all(|s| s.1 != size) {
                    sizes.push((i as f64 * 0.06 + (step as f64 / 16.).ceil() - 1., size))
                }
            }
        }
    } else {
        for w in 8..=512 {
            // Rows of blocks give the height, or the end of the data does.
            sizes.push((0., [w * 8, 0]))
        }
    }
    let mut tries = vec![];
    for (a, [ctb, min, transform]) in blocks {
        for (b, split) in splits {
            if split > ctb - 2 || all && a + b > 2. {
                continue;
            }
            for (c, [hiding, skip]) in flags {
                for (d, qdepth) in groups {
                    if qdepth.is_some_and(|q| q > ctb - 3) || all && c + d > 1. {
                        continue;
                    }
                    for &(e, depth) in depths {
                        for &(f, qp) in &levels {
                            let cost = a + b + c + d + e + f;
                            if cost > 6. || all && cost > 2.5 {
                                continue;
                            }
                            for &(g, size) in &sizes {
                                let size = if size[1] == 0 {
                                    let most = (ROOM / size[0].next_multiple_of(64)).min(4096);
                                    [size[0], if rows > 0 { rows << ctb } else { most & !63 }]
                                } else {
                                    size
                                };
                                let fits = size[0] % (1 << min) == 0 && size[1] % (1 << min) == 0;
                                if !fits || rows > 0 && size[1].div_ceil(1 << ctb) != rows {
                                    continue;
                                }
                                tries.push((
                                    cost + g,
                                    [ctb, min, transform, split],
                                    [hiding, skip],
                                    qdepth,
                                    depth,
                                    qp,
                                    size,
                                ))
                            }
                        }
                    }
                }
            }
        }
    }
    tries.sort_by(|a, b| a.0.total_cmp(&b.0));
    tries.truncate(LIMIT);
    let make = |i: usize| {
        let (_, [ctb, min, transform, split], [hiding, skip], qdepth, depth, qp, size) = tries[i];
        Plan {
            size,
            depth,
            ctb,
            min,
            transform,
            split: [split; 2],
            hiding,
            skip,
            qdepth,
            qp,
            // Kvazaar does without, and has other habits.
            strong: !plan.filter || plan.across,
            ..plan.clone()
        }
    };
    let begin = Instant::now();
    let work = |bench: &mut Bench, i: usize| -> Option<Vec<Plan>> {
        if search.late() || all && begin.elapsed().as_secs() > guess::PATIENCE / 3 {
            return None;
        }
        let p = make(i);
        let parsed = p.parsed()?;
        let h = key.header(&parsed, 0)?;
        let o = bench.run(key, &h, &parsed);
        if o.exact && o.done > 8.min(o.all - 1) {
            return Some(vec![p]);
        }
        // The last row differs with the height, which is only known roughly.
        let near = o.parts > 2 && o.parts + 2 > rows || rows == 0 && o.done > 1500.max(o.all / 3);
        if !all || !near {
            return None;
        }
        let cols = p.size[0].div_ceil(1 << p.ctb);
        let end = o.done.div_ceil(cols) << p.ctb;
        let list = (1..=2 << (p.ctb - p.min)).filter_map(|n| {
            let p = Plan {
                size: [p.size[0], (end + (1 << p.ctb)).checked_sub(n << p.min)?],
                ..p.clone()
            };
            let parsed = p.parsed()?;
            let h = key.header(&parsed, 0)?;
            bench.run(key, &h, &parsed).exact.then_some(p)
        });
        Some(list.collect()).filter(|l: &Vec<Plan>| !l.is_empty())
    };
    // Few plans at a time, as the first ones are the most probable.
    let mut found = vec![];
    let step = 4096;
    for start in (0..tries.len()).step_by(step) {
        let n = step.min(tries.len() - start);
        let list = index::share(
            n,
            index::threads(),
            || Bench::new(ROOM),
            |b, i| work(b, start + i),
        )?;
        found.extend(list.into_iter().flatten().flatten());
        if !found.is_empty() {
            break;
        }
    }
    Some(found)
}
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
            end = end.max(h.first() + o.done);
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
pub fn depth(sets: &[Vec<u8>]) -> Option<usize> {
    use crate::bits::Bits;
    let sps = sets.iter().find(|s| s[0] >> 1 == 33)?;
    let mut b = vec![];
    super::plain(sps, &mut b);
    let mut r = Bits::new(b.get(2..)?);
    r.get(4)?;
    let layers = r.get(3)?;
    r.skip(1 + 96)?;
    let mut skip = 0;
    if layers > 0 {
        for i in 0..8 {
            let (a, b) = (r.flag()?, r.flag()?);
            if i < layers {
                skip += a as usize * 88 + b as usize * 8
            }
        }
        r.skip(skip)?
    }
    r.ue()?;
    if r.ue()? == 3 {
        r.skip(1)?
    }
    r.ue()?;
    r.ue()?;
    if r.flag()? {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    Some(8 + r.ue()?).filter(|d| *d <= 16)
}
