//! Decode superblock rows, publish reference state and replay split jobs.
use super::*;

/// Blocks of a row of superblocks in a tile.
struct Part {
    /// Number of blocks up to its end.
    blocks: usize,
    area: Area,
    /// Lines above the end of the row, if it is the last tile there.
    lines: Option<usize>,
}

impl<'a> Picture<'a> {
    fn new(
        s: &'a Sequence,
        h: &'a Header,
        refs: &'a [Option<Arc<Frame>>; 7],
        scales: &'a [inter::Scale; 7],
    ) -> Self {
        Self { s, h, refs, scales }
    }
}
impl Task {
    /// Decode a frame. None if it is damaged. If there are `many` jobs at a
    /// time, others should not wait long for the results.
    pub(super) fn run(self, shop: &Shop, many: bool, stop: Option<&Arc<AtomicBool>>) -> Option<()> {
        let mut work = shop.tools.take::<Work>();
        let done = self.decode(shop, many, stop, &mut work);
        work.scratch.log.clear();
        shop.tools.give(work);
        done
    }
    fn decode(
        mut self,
        shop: &Shop,
        many: bool,
        stop: Option<&Arc<AtomicBool>>,
        work: &mut Work,
    ) -> Option<()> {
        let (s, h) = (&*self.s, &self.h);
        let picture = Picture::new(s, h, &self.refs, &self.scales);
        work.prepare(s, h);
        let context = Context::new(h, self.cdf.as_ref(), self.after)?;
        let mut post = Post::new((s, h), &mut self.planes, &self.lines.0, (shop, many));
        let job = RowDecoder {
            picture,
            shop,
            split: many && h.frame_end_update,
            n: if s.sb128 { 32 } else { 16 },
            parts: vec![],
            stop,
            data: &self.tiles,
            sources: &self.sources,
            previous: self.previous.as_ref(),
            segments: &mut self.segments,
            motion: &mut self.motion,
            past: std::array::from_fn(|i| s.distance(h.hints[i], h.order) < 0),
        };
        job.rows(work, &mut post, context)?;
        post.close(shop);
        Some(())
    }
}

struct Context {
    start: Box<Cdfs>,
    after: Option<Promise<Box<Cdfs>>>,
}
impl Context {
    fn new(h: &Header, cdf: Option<&Later<Box<Cdfs>>>, after: Promise<Box<Cdfs>>) -> Option<Self> {
        let start = match cdf {
            Some(cdf) => cdf.get()?.restart(),
            None => Cdfs::default_for(h.q),
        };
        let mut after = Some(after);
        if !h.frame_end_update {
            after.take()?.keep(start.clone())
        }

        Some(Self { start, after })
    }
}

impl Work {
    fn prepare(&mut self, s: &Sequence, h: &Header) {
        let Work {
            maps, easel, field, ..
        } = self;
        maps.prepare(s, h);
        for v in &mut easel.lf_tx {
            v.resize(maps.mi.len(), 0);
        }
        field.clear();
        if h.ref_mvs && !h.intra {
            field.resize(h.mi_rows * h.mi_cols / 4, Projected::default())
        }
    }
}
struct RowDecoder<'a> {
    picture: Picture<'a>,
    shop: &'a Shop,
    split: bool,
    n: usize,
    parts: Vec<Part>,

    stop: Option<&'a Arc<AtomicBool>>,
    data: &'a [Vec<u8>],
    sources: &'a [mvpred::Source],
    previous: Option<&'a Field<u8>>,
    segments: &'a mut Option<FieldWriter<u8>>,
    motion: &'a mut Option<FieldWriter<Saved>>,
    past: [bool; 8],
}
impl<'a> RowDecoder<'a> {
    fn tile_row(&self, rows: &[usize], k: usize, context: &Context) -> Vec<Cursor<'a>> {
        let h = self.picture.h;
        let columns = h.tile_cols.len() - 1;
        (h.tile_cols.windows(2).enumerate())
            .map(|(i, cols)| {
                let area = Area {
                    top: rows[0],
                    bottom: rows[1],
                    left: cols[0],
                    right: cols[1],
                };
                let data = &self.data[k * columns + i];
                Cursor::new(h, area, context.start.clone(), data)
            })
            .collect()
    }
    fn rows(mut self, work: &mut Work, post: &mut Post, mut context: Context) -> Option<()> {
        let h = self.picture.h;
        let columns = h.tile_cols.len() - 1;
        for (k, rows) in h.tile_rows.windows(2).enumerate() {
            work.scratch.above.reset(work.maps.stride);
            let mut tiles = self.tile_row(rows, k, &context);
            for row in (rows[0]..rows[1]).step_by(self.n) {
                self.decode(work, post, &mut tiles, row)?;
                if self.stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                    return None;
                }
            }
            if (k * columns..(k + 1) * columns).contains(&h.context_tile)
                && let Some(after) = context.after.take()
            {
                after.keep(tiles.swap_remove(h.context_tile % columns).cdf)
            }
        }
        if let Some(after) = context.after {
            after.keep(context.start)
        }

        self.replay(work, post)
    }
    fn decode(
        &mut self,
        work: &mut Work,
        post: &mut Post,
        tiles: &mut [Cursor],
        row: usize,
    ) -> Option<()> {
        let h = self.picture.h;
        let end = (row + self.n).min(h.mi_rows);
        if !work.field.is_empty() {
            for top in (row / 2..end / 2).step_by(8) {
                mvpred::motion_rows(self.sources, h, top, &mut work.field)
            }
        }
        let previous = self.previous.map(|f| f.get(end));

        let columns = tiles.len();
        for (i, cursor) in tiles.iter_mut().enumerate() {
            let area = cursor.area;
            self.decode_tile(work, post, cursor, (row, previous))?;
            let lines = (i + 1 == columns).then_some(4 * (row + self.n));
            self.finish_part(work, post, area, lines);
        }

        publish_segments(self.segments, &work.maps, h, row..end);
        publish_motion(self.motion, &work.maps, (h, &self.past), row..end);
        Some(())
    }

    fn finish_part(&mut self, work: &Work, post: &mut Post, area: Area, lines: Option<usize>) {
        if self.split {
            self.parts.push(Part {
                blocks: work.scratch.log.len(),
                area,
                lines,
            })
        } else if let Some(end) = lines {
            post.step(&work.maps, &work.easel.lf_tx, end, self.shop)
        }
    }
    fn decode_tile(
        &self,
        work: &mut Work,
        post: &mut Post,
        cursor: &mut Cursor,
        (row, previous): (usize, Option<&[u8]>),
    ) -> Option<()> {
        let picture = self.picture;
        let memory = (&mut work.maps, &mut work.scratch);
        let prediction = (previous, work.field.as_slice());
        let area = cursor.area;
        let mut t = Tile::new(picture, cursor, memory, prediction);
        for col in (area.left..area.right).step_by(self.n) {
            t.superblock(row, col)?;
            if self.split {
                continue;
            }
            let log = &mut t.t.log;
            Paint::new(picture, area, post.canvas, (t.m, &mut work.easel)).blocks(
                log,
                &mut Default::default(),
                log.len(),
            );
            log.clear()
        }
        t.intact().then_some(())
    }
    fn replay(self, work: &mut Work, post: &mut Post) -> Option<()> {
        let (picture, shop) = (self.picture, self.shop);
        let Work {
            maps,
            scratch,
            easel,
            ..
        } = work;
        let mut at = Default::default();
        for part in self.parts {
            let planes = &mut *post.canvas;

            Paint::new(picture, part.area, planes, (maps, easel)).blocks(
                &scratch.log,
                &mut at,
                part.blocks,
            );
            if let Some(end) = part.lines {
                post.step(maps, &easel.lf_tx, end, shop);
                if self.stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                    return None;
                }
            }
        }

        Some(())
    }
}

fn publish_segments(
    segments: &mut Option<FieldWriter<u8>>,
    maps: &Maps,
    h: &Header,

    rows: std::ops::Range<usize>,
) {
    if let Some(to) = segments {
        let end = rows.end;
        for r in rows {
            let from = &maps.mi[r * maps.stride..][..h.mi_cols];
            for (to, m) in to.cells.from(r * h.mi_cols).iter_mut().zip(from) {
                *to = m.segment
            }
        }
        to.finish(end, h.mi_cols)
    }
}
fn publish_motion(
    motion: &mut Option<FieldWriter<Saved>>,
    maps: &Maps,

    (h, past): (&Header, &[bool; 8]),
    rows: std::ops::Range<usize>,
) {
    if let Some(to) = motion {
        let end = rows.end;
        for r in rows.step_by(2) {
            // The last of each group of four blocks counts.
            let from = &maps.mi[(r + 1) * maps.stride..][..h.mi_cols];
            let to = &mut to.cells.from(r / 2 * h.mi_cols / 2)[..h.mi_cols / 2];
            for (to, m) in to.iter_mut().zip(from.iter().skip(1).step_by(2)) {
                *to = Saved::of(m, past)
            }
        }
        to.finish(end / 2, h.mi_cols / 2)
    }
}
