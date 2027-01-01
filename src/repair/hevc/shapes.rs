//! Generate HEVC shape candidates in stable cost and bitstream order.

use super::*;

type Choices<T> = Vec<(f64, T)>;

#[derive(Clone, Copy)]
struct Shape {
    size: [usize; 2],
    blocks: [usize; 4],
    flags: [bool; 2],
    qdepth: Option<usize>,
    depth: usize,
    qp: i32,
}

impl Shape {
    fn apply(self, plan: &Plan) -> Plan {
        let Self {
            size,
            blocks: [ctb, min, transform, split],
            flags: [hiding, skip],
            qdepth,
            depth,
            qp,
        } = self;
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
    }
}

fn blocks() -> Choices<[usize; 3]> {
    let mut blocks: Choices<[usize; 3]> = vec![];
    for (i, ctb) in [6, 5, 4].into_iter().enumerate() {
        for min in 3..=ctb.min(5) {
            for transform in (2..=5.min(ctb)).rev() {
                let odd = (min - 3) * 3 + (5.min(ctb) - transform) * 2;
                blocks.push((i as f64 + odd as f64, [ctb, min, transform]))
            }
        }
    }
    blocks
}

fn layouts(all: bool) -> Choices<[usize; 4]> {
    let splits = [(0., 0), (1., 1), (1.5, 2), (3., 3)];
    let mut layouts = vec![];
    for (a, [ctb, min, transform]) in blocks() {
        for (b, split) in splits {
            if split > ctb - 2 || all && a + b > 2. {
                continue;
            }
            layouts.push((a + b, [ctb, min, transform, split]));
        }
    }
    layouts
}

fn tools(ctb: usize, all: bool) -> Vec<(f64, f64, [bool; 2], Option<usize>)> {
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
    let mut list = vec![];
    for (c, flags) in flags {
        for (d, qdepth) in groups {
            if qdepth.is_some_and(|q| q > ctb - 3) || all && c + d > 1. {
                continue;
            }
            list.push((c, d, flags, qdepth));
        }
    }
    list
}

fn levels(step: i32) -> Choices<i32> {
    // What the slice adds to the usual value tells little if it is nothing.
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
    levels
}

fn sizes(all: bool) -> Choices<[usize; 2]> {
    let mut sizes: Choices<[usize; 2]> = vec![];
    if all {
        // Rows of blocks give the height, or the end of the data does.
        return (8..=512).map(|w| (0., [w * 8, 0])).collect();
    }
    for (i, s) in SIZES.iter().enumerate() {
        for step in [8, 16, 32, 64] {
            let size = s.map(|v| v.next_multiple_of(step));
            if sizes.iter().all(|s| s.1 != size) {
                sizes.push((i as f64 * 0.06 + (step as f64 / 16.).ceil() - 1., size))
            }
        }
    }
    sizes
}

fn fitting(size: [usize; 2], rows: usize, ctb: usize, min: usize) -> Option<[usize; 2]> {
    let size = if size[1] == 0 {
        let most = (ROOM / size[0].next_multiple_of(64)).min(4096);
        [size[0], if rows > 0 { rows << ctb } else { most & !63 }]
    } else {
        size
    };
    let grid = 1 << min;
    let fits = size.iter().all(|n| n.is_multiple_of(grid));
    let aligned = rows == 0 || size[1].div_ceil(1 << ctb) == rows;
    (fits && aligned).then_some(size)
}

struct SearchSpace {
    rows: usize,
    deep: bool,
    levels: Choices<i32>,
    sizes: Choices<[usize; 2]>,
    tries: Choices<Shape>,
}

impl SearchSpace {
    fn expand(&mut self, base: f64, shape: Shape) {
        let [ctb, min, ..] = shape.blocks;
        for &(f, qp) in &self.levels {
            let cost = base + f;
            if cost > 6. || self.deep && cost > 2.5 {
                continue;
            }
            for &(g, size) in &self.sizes {
                if let Some(size) = fitting(size, self.rows, ctb, min) {
                    self.tries.push((cost + g, Shape { size, qp, ..shape }));
                }
            }
        }
    }

    fn ranked(mut self, sao: bool) -> Choices<Shape> {
        let depths = [(0., 8), (1., 10)];
        for (layout, blocks) in layouts(self.deep) {
            for (c, d, flags, qdepth) in tools(blocks[0], self.deep) {
                for &(e, depth) in &depths[..=usize::from(sao)] {
                    let shape = Shape {
                        size: [0; 2],
                        blocks,
                        flags,
                        qdepth,
                        depth,
                        qp: 0,
                    };
                    self.expand(layout + c + d + e, shape);
                }
            }
        }
        self.tries.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.tries.truncate(LIMIT);
        self.tries
    }
}

struct Trial<'a> {
    plan: &'a Plan,
    key: &'a Unit,
    search: &'a Search<'a>,
    rows: usize,
    begin: Instant,
}

impl Trial<'_> {
    fn expired(&self) -> bool {
        let late = self.begin.elapsed().as_secs() > guess::PATIENCE / 3;
        self.search.late() || self.search.deep && late
    }
    fn evaluate(&self, bench: &mut Bench, shape: Shape) -> Option<Vec<Plan>> {
        let all = self.search.deep;
        if self.expired() {
            return None;
        }
        let p = shape.apply(self.plan);
        let key = self.key;
        let rows = self.rows;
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
        self.try_heights(bench, p, o.done)
    }
    fn try_heights(&self, bench: &mut Bench, p: Plan, done: usize) -> Option<Vec<Plan>> {
        let key = self.key;
        let cols = p.size[0].div_ceil(1 << p.ctb);
        let end = done.div_ceil(cols) << p.ctb;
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
    }
}

pub(super) fn shapes(plan: &Plan, key: &Unit, head: &Head, search: &Search) -> Option<Vec<Plan>> {
    let rows = head.rows();
    let space = SearchSpace {
        rows,
        deep: search.deep,
        levels: levels(head.qp() - plan.qp),
        sizes: sizes(search.deep),
        tries: vec![],
    };
    let tries = space.ranked(plan.sao);
    let trial = Trial {
        plan,
        key,
        search,
        rows,
        begin: Instant::now(),
    };
    test_batches(&trial, &tries)
}

fn test_batches(trial: &Trial<'_>, tries: &[(f64, Shape)]) -> Option<Vec<Plan>> {
    // Few plans at a time, as the first ones are the most probable.
    let mut found = vec![];
    let step = 4096;
    for start in (0..tries.len()).step_by(step) {
        let n = step.min(tries.len() - start);
        let list = index::share(
            n,
            index::threads(),
            || Bench::new(ROOM),
            |b, i| trial.evaluate(b, tries[start + i].1),
        )?;
        found.extend(list.into_iter().flatten().flatten());
        if !found.is_empty() {
            break;
        }
    }
    Some(found)
}

#[test]
fn partial_rows_respect_the_transform_grid_and_luma_room() {
    assert_eq!(fitting([1920, 0], 17, 6, 3), Some([1920, 1088]));
    assert_eq!(fitting([1920, 1080], 16, 6, 3), None);
    assert_eq!(fitting([1919, 1080], 17, 6, 3), None);
    let [w, h] = fitting([4096, 0], 0, 6, 3).unwrap();
    assert!(w * h <= ROOM && h.is_multiple_of(64));
    assert_eq!(levels(0).iter().find(|v| v.0 == 0.).unwrap().1, 26);
}
