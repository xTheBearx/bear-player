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
    avc::probe::{Bench, Head, Numbers, Piece, Plan, head},
    demux::Codec,
    index,
};
use std::time::Instant;
mod pictures;
mod ranking;
mod trials;
use pictures::pictures;
use ranking::{orders, rank_headers};
use trials::ROOM;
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
/// Only keep parameter sets used by more than one in twenty slices.
fn common_ids(units: &[Unit]) -> Vec<usize> {
    let mut ids: Vec<_> = units.iter().map(|u| u.head.id).collect();
    ids.sort_unstable();
    ids.chunk_by(|a, b| a == b)
        .filter(|group| group.len() * 20 > units.len())
        .take(8)
        .map(|group| group[0])
        .collect()
}

fn units(sample: &Sample) -> Vec<Unit> {
    sample
        .units
        .iter()
        .filter_map(|u| {
            Some(Unit {
                head: head(&u.data)?,
                piece: Piece::new(&u.data),
            })
        })
        .take(500)
        .collect()
}

struct Evidence<'a> {
    sample: &'a Sample,
    units: &'a [Unit],
    fresh: bool,
    say: &'a dyn Fn(&str) -> Option<f64>,
}

impl Evidence<'_> {
    fn whole(&self, head: &Head) -> bool {
        if self.fresh {
            head.idr
        } else {
            head.kind.intra()
        }
    }

    fn keys(&self) -> Vec<&Unit> {
        // Large intra slices prove most. The first one tells the width.
        let mut keys: Vec<_> = self
            .units
            .iter()
            .filter(|u| self.whole(&u.head))
            .take(8)
            .collect();
        keys.sort_by_key(|u| std::cmp::Reverse(u.piece.len().min(200_000)));
        keys
    }

    fn find(&self, search: &Search) -> Option<Plan> {
        let plans = orders(self.units)?;
        let mut heads = rank_headers(self.units, plans, |h| self.whole(h))?;
        let fixed = (self.say)("cabac");
        heads.retain(|h| fixed.is_none_or(|v| (v != 0.) == h.1.cabac));
        index::active()?;
        let (count, limit) = if search.deep { (1, 8) } else { (2, 40) };
        heads.truncate(limit);
        for key in self.keys().into_iter().take(count) {
            if let Some(plan) = self.try_key(search, key, &heads)? {
                return Some(plan);
            }
        }
        None
    }

    fn try_key(&self, search: &Search, key: &Unit, heads: &[(f64, Plan)]) -> Option<Option<Plan>> {
        // Plans reading the same bits can share the expensive width search.
        let mut tried = std::collections::HashMap::new();
        let transform = (self.say)("8x8dct").map(|v| v != 0.);
        for (_, plan) in heads {
            index::active()?;
            let (sps, pps) = plan.parsed()?;
            let Some(h) = key.piece.header(&sps, &pps).filter(|h| h.aligned) else {
                continue;
            };
            let step = h.header.qp - pps.qp;
            let place = (h.place, step, plan.cabac, plan.frame_only);
            let scope = if search.deep { ", all widths" } else { "" };
            (search.report)(format!("Trying settings of H.264{scope}…"));
            let entry = tried.entry(place).or_insert_with(|| {
                let tries = trials::options(plan, step, search.deep, transform);
                shapes(plan, key, &tries, search)
            });
            for shape in entry.as_ref()? {
                if let Some(p) = refine(self, fitted(plan, shape)) {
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

fn fitted(plan: &Plan, shape: &Plan) -> Plan {
    Plan {
        cols: shape.cols,
        rows: shape.rows,
        transform8: shape.transform8,
        mbaff: shape.mbaff,
        qp: shape.qp,
        ..plan.clone()
    }
}

pub fn search(sample: &Sample, notes: &[String], search: &Search) -> Option<Video> {
    let units = units(sample);
    let told = told(notes);
    let evidence = Evidence {
        sample,
        units: &units,
        fresh: units.iter().any(|u| u.head.idr),
        say: &|key| told.as_ref().and_then(|t| t(key)),
    };
    let plan = evidence.find(search)?;
    let from = if told.is_some() {
        "using what the encoder wrote about its settings"
    } else {
        "with guessed settings, so colours may be slightly off"
    };
    Some(Video::avc(plan.sets(), from))
}

/// Sizes and coding tools with which a slice ends exactly.
fn shapes(plan: &Plan, key: &Unit, tries: &[trials::Shape], search: &Search) -> Option<Vec<Plan>> {
    let begin = Instant::now();
    let work = |bench: &mut Bench, i: usize| -> Option<Plan> {
        if search.late() || search.deep && begin.elapsed().as_secs() > guess::PATIENCE / 4 {
            return None;
        }
        let trials::Shape {
            cols,
            transform8,
            mbaff,
            qp,
        } = tries[i];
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
    let found = trials::run(tries.len(), ROOM, work)?;
    Some(found.into_iter().flatten().collect())
}
/// Complete a plan that fits one slice, or refuse it.
fn refine(evidence: &Evidence<'_>, mut plan: Plan) -> Option<Plan> {
    let shape = measure_slices(evidence, &plan)?;
    let rows = shape.end / plan.cols * (1 + shape.field as usize);
    if !nearly(shape.good, shape.count) || shape.end % plan.cols != 0 || !(2..=256).contains(&rows)
    {
        return None;
    }
    // Unlikely shapes need more than one witness.
    if shape.good < 2 && !(plan.cols < rows * 4 && rows < plan.cols * 4) {
        return None;
    }
    plan.rows = rows;
    pictures(evidence, plan)
}

#[derive(Default)]
struct Extent {
    good: usize,
    count: usize,
    end: usize,
    field: bool,
}

/// The slices of a picture add up to its height.
fn measure_slices(evidence: &Evidence<'_>, plan: &Plan) -> Option<Extent> {
    let mut bench = Bench::new(trials::area(plan)?);
    let (sps, pps) = plan.parsed()?;
    let mut shape = Extent::default();
    let keys = evidence.units.iter().filter(|u| evidence.whole(&u.head));
    for u in keys.take(24) {
        index::active()?;
        shape.count += 1;
        let Some(start) = u.piece.header(&sps, &pps) else {
            continue;
        };
        let o = bench.run(&u.piece, &start.header, &sps, &pps);
        if o.exact {
            shape.good += 1;
            let first = o.first << plan.mbaff as usize;
            shape.end = shape.end.max(first + o.done);
            shape.field |= start.header.field()
        }
    }
    Some(shape)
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
/// Score the possible quantizers with a workspace sized to this picture.
fn curve(
    units: &[Unit],
    room: usize,
    plans: Vec<(i32, Plan)>,
    test: &(dyn Fn(&Bench) -> f64 + Sync),
) -> Option<Vec<(i32, f64)>> {
    let work = |bench: &mut Bench, i: usize| {
        let (v, p) = &plans[i];
        Some((*v, seams(bench, units, p, test)?))
    };
    let list = trials::run(plans.len(), room, work)?;
    Some(list.into_iter().flatten().collect())
}
