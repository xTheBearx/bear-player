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
        let stopped = || stop.is_some_and(|s| s.load(Ordering::Relaxed));
        let (s, h) = (&*self.s, &self.h);

        let picture = Picture {
            s,
            h,
            refs: &self.refs,
            scales: &self.scales,
        };

        work.prepare(s, h);
        let start = match &self.cdf {
            Some(cdf) => cdf.get()?.restart(),
            None => Cdfs::default_for(h.q),
        };
        let mut after = Some(self.after);
        let split = many && h.frame_end_update;
        if !h.frame_end_update {
            after.take()?.keep(start.clone())
        }
        let past: [bool; 8] = std::array::from_fn(|i| s.distance(h.hints[i], h.order) < 0);
        let mut post = Post::new(s, h, &mut self.planes, &self.lines.0, shop, many);
        let columns = h.tile_cols.len() - 1;
        let n = if s.sb128 { 32 } else { 16 };

        let mut rows_job = RowDecoder {
            picture,
            shop,
            split,
            n,
            parts: Vec::new(),
        };
        for (k, rows) in h.tile_rows.windows(2).enumerate() {
            work.scratch.above.reset(work.maps.stride);
            let mut tiles: Vec<_> = (h.tile_cols.windows(2).enumerate())
                .map(|(i, cols)| {
                    let area = Area {
                        top: rows[0],
                        bottom: rows[1],
                        left: cols[0],
                        right: cols[1],
                    };
                    let data = &self.tiles[k * columns + i];
                    Cursor::new(h, area, start.clone(), data)
                })
                .collect();
            for row in (rows[0]..rows[1]).step_by(n) {
                let end = (row + n).min(h.mi_rows);
                if !work.field.is_empty() {
                    for top in (row / 2..end / 2).step_by(8) {
                        mvpred::motion_rows(&self.sources, h, top, &mut work.field)
                    }
                }
                let previous = self.previous.as_ref().map(|f| f.get(end));

                rows_job.decode(work, &mut post, &mut tiles, row, previous)?;
                publish_segments(&mut self.segments, &work.maps, h, row, end);
                publish_motion(&mut self.motion, &work.maps, h, row, end, &past);
                if stopped() {
                    return None;
                }
            }
            if (k * columns..(k + 1) * columns).contains(&h.context_tile)
                && let Some(after) = after.take()
            {
                after.keep(tiles.swap_remove(h.context_tile % columns).cdf)
            }
        }
        if let Some(after) = after {
            after.keep(start)
        }

        rows_job.replay(work, &mut post, stopped)?;
        post.close(shop);
        Some(())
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
}
impl RowDecoder<'_> {
    fn decode(
        &mut self,
        work: &mut Work,
        post: &mut Post,
        tiles: &mut [Cursor],
        row: usize,
        previous: Option<&[u8]>,
    ) -> Option<()> {
        let (picture, shop, n, split) = (self.picture, self.shop, self.n, self.split);
        let columns = tiles.len();
        let Work {
            maps,
            scratch,
            easel,
            field,
        } = work;
        for (i, cursor) in tiles.iter_mut().enumerate() {
            let area = cursor.area;
            let mut t = Tile::new(picture, cursor, maps, previous, field, scratch);
            for col in (area.left..area.right).step_by(n) {
                t.superblock(row, col)?;
                if split {
                    continue;
                }
                let log = &mut t.t.log;

                Paint::new(picture, area, post.canvas, t.m, easel).blocks(
                    log,
                    &mut Default::default(),
                    log.len(),
                );
                log.clear()
            }
            if !t.intact() {
                return None;
            }
            let lines = (i + 1 == columns).then_some(4 * (row + n));
            if split {
                self.parts.push(Part {
                    blocks: scratch.log.len(),
                    area,
                    lines,
                })
            } else if let Some(end) = lines {
                post.step(maps, &easel.lf_tx, end, shop)
            }
        }

        Some(())
    }
    fn replay(self, work: &mut Work, post: &mut Post, stopped: impl Fn() -> bool) -> Option<()> {
        let Self {
            picture,
            shop,
            parts,
            ..
        } = self;
        let Work {
            maps,
            scratch,
            easel,
            ..
        } = work;
        let mut at = Default::default();
        for part in parts {
            let planes = &mut *post.canvas;

            Paint::new(picture, part.area, planes, maps, easel).blocks(
                &scratch.log,
                &mut at,
                part.blocks,
            );
            if let Some(end) = part.lines {
                post.step(maps, &easel.lf_tx, end, shop);
                if stopped() {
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
    row: usize,
    end: usize,
) {
    if let Some(to) = segments {
        for r in row..end {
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
    h: &Header,
    row: usize,
    end: usize,
    past: &[bool; 8],
) {
    if let Some(to) = motion {
        for r in (row..end).step_by(2) {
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
