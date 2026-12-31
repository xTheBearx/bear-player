//! Schedule VP9 tile parsing, probability adaptation, row publication and reconstruction.
use super::*;

pub(super) struct Schedule<'a> {
    pub(super) order: Order,
    pub(super) stop: Option<&'a Arc<AtomicBool>>,
}
impl Schedule<'_> {
    fn active(&self) -> Option<()> {
        (!self.stop.is_some_and(|s| s.load(Ordering::Relaxed))).then_some(())
    }
}

/// Where the superblock rows of a frame begin and end in the log.
#[derive(Clone, Copy)]
struct Part {
    blocks: usize,
    /// First column of the tile.
    start: usize,
}

struct Entropy<'a> {
    old: &'a Probs,
    probs: Probs,
    after: Option<Promise<Probs>>,
    adapts: bool,
}
impl<'a> Entropy<'a> {
    fn read(
        h: &mut Header,
        data: &[u8],
        old: &'a Probs,
        (after, order): (Promise<Probs>, Order),
    ) -> Option<Self> {
        let probs = compressed(data, h, old)?;
        let adapts = !h.error_resilient && !h.parallel;
        let mut after = Some(after);
        if !adapts && order == Order::Rows {
            after.take()?.keep(probs.clone());
        }

        Some(Self {
            old,
            probs,
            after,
            adapts,
        })
    }
    fn finish(mut self, counts: &probs::Counts, intra: bool, after_key: bool) {
        if let Some(after) = self.after {
            if self.adapts {
                self.probs.adapt(self.old, counts, intra, after_key);
            }
            after.keep(self.probs)
        }
    }
}
impl Task {
    /// Decode a frame. None if it is damaged.
    pub(super) fn run(
        mut self,
        data: &[u8],
        shop: &Shop,
        schedule: Schedule<'_>,
        after: Promise<Probs>,
    ) -> Option<()> {
        let mut work = shop.tools.take::<Work>();
        let mut buffers = shop.tools.take::<inter::Buffers>();

        let done = self.decode(data, schedule, after, (&mut work, &mut buffers));
        if done.is_some() {
            work.log.rewind()
        } else {
            work.log.clear()
        }
        shop.tools.give(work);
        shop.tools.give(buffers);
        done
    }

    fn decode(
        &mut self,
        data: &[u8],
        schedule: Schedule<'_>,
        after: Promise<Probs>,
        (work, buffers): (&mut Work, &mut inter::Buffers),
    ) -> Option<()> {
        self.mi.cells.from(0).fill(Mi::default());
        let old = self.probs.get()?;
        let h = &mut self.h;
        let entropy = Entropy::read(h, data, old, (after, schedule.order))?;
        let sources = inter::Sources {
            refs: &self.refs,
            scales: self.scales,
        };
        let paint = Paint::new(h, sources, (&mut self.planes, buffers), &self.lines.0);
        let job = Reconstruct {
            paint,
            work,
            mi: &mut self.mi,
            old_mi: self.old_mi.as_ref(),
            segments: self.segments.as_ref(),
            map: self.map.as_mut(),
            schedule,
            parts: vec![],
        };
        job.execute(data, entropy, self.after_key)
    }
}
fn compressed(data: &[u8], h: &mut Header, old: &Probs) -> Option<Probs> {
    let mut probs = old.clone();
    let mut r = Reader::new(data.get(h.compressed.clone())?);
    if r.flag() {
        return None;
    }
    probs.read(&mut r, &mut h.modes)?;
    if !r.intact() {
        return None;
    }

    Some(probs)
}

struct Reconstruct<'a> {
    paint: Paint<'a>,
    work: &'a mut Work,
    mi: &'a mut FieldWriter<Mi>,
    old_mi: Option<&'a Field<Mi>>,
    segments: Option<&'a Field<u8>>,
    map: Option<&'a mut FieldWriter<u8>>,
    schedule: Schedule<'a>,
    parts: Vec<Part>,
}

fn cut(i: usize, all: usize, log: usize) -> usize {
    ((i * all.div_ceil(8)) >> log << 3).min(all)
}
type Column<'data> = (Reader<'data>, [usize; 2]);

/// Keep earlier tiles when a later column is incomplete. Tile-order decoding
/// consumes the valid prefix before reporting damage.
fn columns<'data>(data: &mut &'data [u8], h: &Header, tile_row: usize) -> Vec<Column<'data>> {
    let (cols, rows) = (1 << h.tile_cols, 1 << h.tile_rows);
    let mut tiles = vec![];
    for col in 0..cols {
        let tile = cut_tile(data, tile_row + 1 < rows || col + 1 < cols);

        let Some(bytes) = tile.filter(|t| !t.is_empty()) else {
            break;
        };
        let mut r = Reader::new(bytes);
        if r.flag() {
            break;
        }
        let area = [
            cut(col, h.cols, h.tile_cols),
            cut(col + 1, h.cols, h.tile_cols),
        ];
        tiles.push((r, area))
    }

    tiles
}
impl Reconstruct<'_> {
    fn execute(mut self, data: &[u8], entropy: Entropy, after_key: bool) -> Option<()> {
        let h = self.paint.h;
        let data = data.get(h.compressed.end..)?;
        self.work.counts.clear();
        self.work.above.clear(h.cols);
        self.parse(data, &entropy.probs)?;
        entropy.finish(&self.work.counts, h.modes.intra, after_key);
        self.finish()
    }
    fn parse(&mut self, mut data: &[u8], probs: &Probs) -> Option<()> {
        let h = self.paint.h;
        let order = self.schedule.order;
        let (cols, rows) = (1 << h.tile_cols, 1 << h.tile_rows);
        for tile_row in 0..rows {
            let (top, bottom) = (
                cut(tile_row, h.rows, h.tile_rows),
                cut(tile_row + 1, h.rows, h.tile_rows),
            );

            let mut tiles = columns(&mut data, h, tile_row);
            let fine = tiles.len() == cols;
            if !fine && order != Order::Tiles {
                return None;
            }

            self.rows(&mut tiles, (top, bottom), probs)?;
            if !fine {
                return None;
            }
        }

        Some(())
    }

    fn rows(
        &mut self,
        tiles: &mut [Column],
        (top, bottom): (usize, usize),
        probs: &Probs,
    ) -> Option<()> {
        let order = self.schedule.order;
        let count = tiles.len();
        // Pairs of a row and the tiles in it, in either order.
        let steps = (bottom - top).div_ceil(8);
        for k in 0..steps * count {
            let (row, tile) = match order {
                Order::Tiles => (k % steps, k / steps),
                _ => (k / count, k % count),
            };
            let row = top + row * 8;

            self.decode_row(&mut tiles[tile], row, probs)?;
            if order != Order::Tiles && tile + 1 == count {
                self.publish(row)?;
            }
        }

        Some(())
    }
    fn decode_row(&mut self, column: &mut Column<'_>, row: usize, probs: &Probs) -> Option<()> {
        let h = self.paint.h;
        let order = self.schedule.order;
        let (r, [start, stop]) = column;
        let end = (row + 8).min(h.rows);
        let mut t = Tile {
            h,
            probs,
            w: self.work,
            mi: &mut self.mi.cells,
            old_mi: self.old_mi.map_or(&[], |m| m.get(end)),
            segments: self.segments.map_or(&[], |m| m.get(end)),
            r: r.clone(),
            left: Left::default(),
            start: *start,
            end: *stop,
        };

        Self::superblocks(&mut self.paint, &mut t, row, order)?;
        *r = t.r;
        if order == Order::Split {
            self.parts.push(Part {
                blocks: self.work.log.blocks.len(),
                start: *start,
            })
        }
        Some(())
    }

    fn superblocks(paint: &mut Paint, t: &mut Tile, row: usize, order: Order) -> Option<()> {
        for col in (t.start..t.end).step_by(8) {
            t.superblock(row, col)?;
            if order != Order::Split {
                paint.immediate(t)?;
            }
        }
        if !t.r.intact() {
            return None;
        }

        Some(())
    }
    fn publish(&mut self, row: usize) -> Option<()> {
        let h = self.paint.h;
        let end = (row + 8).min(h.rows);
        if let Some(map) = &mut self.map {
            for i in row * h.cols..end * h.cols {
                map.cells[i] = self.mi.cells[i].segment
            }
            map.finish(end, h.cols)
        }
        self.mi.finish(end, h.cols);
        if self.schedule.order == Order::Rows {
            self.paint.finish(self.mi.cells.all(), row)
        }

        self.schedule.active()
    }
    fn finish(mut self) -> Option<()> {
        let h = self.paint.h;
        let paint = &mut self.paint;
        let mi = self.mi.cells.all();
        match self.schedule.order {
            Order::Tiles => {
                if let Some(map) = &mut self.map {
                    for (to, m) in map.cells.from(0).iter_mut().zip(mi) {
                        *to = m.segment
                    }
                }
                for row in (0..h.rows).step_by(8) {
                    paint.filter.row(paint.planes, mi, row)
                }
            }
            Order::Rows => (),
            Order::Split => {
                let count = 1usize << h.tile_cols;
                for (k, part) in self.parts.into_iter().enumerate() {
                    paint.blocks(mi, &mut self.work.log, part)?;
                    if k % count + 1 == count {
                        paint.finish(mi, k / count * 8);

                        self.schedule.active()?;
                    }
                }
            }
        }
        Some(())
    }
}
/// Reconstructs parsed blocks.
struct Paint<'a> {
    h: &'a Header,
    sources: inter::Sources<'a>,
    planes: &'a mut [Plane<Writer<u16>>; 3],
    buffers: &'a mut inter::Buffers,
    filter: deblock::Filter<'a>,
    lines: &'a Progress,
    /// Position in the log and next block.
    mark: residual::Mark,
    next: usize,
}

impl<'a> Paint<'a> {
    fn new(
        h: &'a Header,
        sources: inter::Sources<'a>,
        (planes, buffers): (&'a mut [Plane<Writer<u16>>; 3], &'a mut inter::Buffers),
        lines: &'a Progress,
    ) -> Self {
        Self {
            h,
            sources,
            planes,
            buffers,
            filter: deblock::Filter::new(h),
            lines,
            mark: Default::default(),
            next: 0,
        }
    }
    fn immediate(&mut self, t: &mut Tile) -> Option<()> {
        let part = Part {
            blocks: t.w.log.blocks.len(),
            start: t.start,
        };
        self.blocks(t.mi.all(), &mut t.w.log, part)?;
        t.w.log.rewind();
        self.rewind();
        Some(())
    }
    fn rewind(&mut self) {
        self.mark = Default::default();
        self.next = 0
    }
    /// Reconstruct the blocks of a tile up to a place in the log.
    fn blocks(&mut self, mi: &[Mi], log: &mut residual::Log, part: Part) -> Option<()> {
        let h = self.h;
        while self.next < part.blocks {
            let at = log.blocks[self.next].map(|v| v as usize);
            let m = &mi[at[0] * h.cols + at[1]];
            if m.inter() {
                inter::predict((h, &self.sources), (self.planes, self.buffers), m, at)?
            }
            residual::paint((h, m), self.planes, (log, &mut self.mark), (at, part.start));
            self.next += 1
        }
        Some(())
    }
    /// Filter what no prediction needs any more after a row of superblocks,
    /// and publish what does not change any more.
    fn finish(&mut self, mi: &[Mi], row: usize) {
        if row >= 8 {
            self.filter.row(self.planes, mi, row - 8)
        }
        let mut lines = (row * 8).saturating_sub(16);
        if row + 8 >= self.h.rows {
            self.filter.row(self.planes, mi, row);
            lines = usize::MAX
        }
        for (i, p) in self.planes.iter_mut().enumerate() {
            p.open(lines >> self.h.format.sub(i).1)
        }
        self.lines.set(lines)
    }
}

#[test]
fn partial_column_at_right_edge_and_missing_second_tile() {
    let header = Header {
        cols: 65,
        tile_cols: 1,
        ..Header::default()
    };
    let mut both = &[0, 0, 0, 2, 0, 0, 0, 0][..];
    let tiles = columns(&mut both, &header, 0);
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[0].1, [0, 32]);
    assert_eq!(tiles[1].1, [32, 65]);
    assert!(both.is_empty());
    let mut missing = &[0, 0, 0, 2, 0, 0][..];
    assert_eq!(columns(&mut missing, &header, 0).len(), 1);
    assert!(missing.is_empty());
}
