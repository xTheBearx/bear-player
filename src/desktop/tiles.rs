//! Refine the visible portion of a large photograph after panning stops.
use super::*;

type View<'a> = Option<(&'a Playback, Rect)>;
type Region = [usize; 4];
const SETTLE: Duration = Duration::from_millis(90);

#[derive(Default)]
pub(crate) struct Tiles {
    loader: engine::Loader,
    requested: Option<(Region, Instant)>,
    waiting: Option<Playback>,
    ready: Option<(Region, Playback)>,
}

fn visible(area: Rect, window: (i32, i32)) -> Option<Region> {
    let (w, h) = window;
    let screen = Rect::new(0, 0, w.try_into().ok()?, h.try_into().ok()?);
    let r = screen.intersection(area)?;
    let span = |n: u32| n.min(4096) as usize;
    let width = span(r.width());
    let height = span(r.height());
    let x = (r.x() - area.x()) as usize + (r.width() as usize - width) / 2;
    let y = (r.y() - area.y()) as usize + (r.height() as usize - height) / 2;
    Some([x, y, width, height])
}

impl Tiles {
    pub(super) fn deadline(&self) -> Option<Duration> {
        let (_, since) = self.requested?;
        if self.ready.is_some() {
            return None;
        }
        if self.loader.busy() || self.waiting.is_some() {
            return Some(Duration::from_millis(4));
        }
        Some(SETTLE.saturating_sub(since.elapsed()))
    }

    pub(crate) fn reset(&mut self) {
        self.loader.cancel();
        self.requested = None;
        self.ready = None;
        self.waiting = None;
    }

    fn request(&mut self, target: Region, path: &std::path::Path) {
        if self.requested.is_none_or(|(r, _)| r != target) {
            self.reset();
            self.requested = Some((target, Instant::now()));
        }
        if let Some((r, t)) = self.requested
            && t.elapsed() >= SETTLE
            && !self.loader.busy()
            && self.waiting.is_none()
            && self.ready.is_none()
        {
            self.loader.open_region(path.to_owned(), r);
        }
    }

    fn poll(&mut self, target: Region) -> Result<(), String> {
        if let Some((result, _, _)) = self.loader.poll() {
            self.waiting = Some(result?);
        }
        if let Some(m) = &mut self.waiting
            && m.poll(0.)?
        {
            if [m.source.w, m.source.h] != target[2..] || m.output.frames.is_empty() {
                return Err("Image changed while loading detail".into());
            }
            self.ready = Some((target, self.waiting.take().unwrap()));
            crate::wake::invalidate();
        }
        Ok(())
    }

    pub(super) fn display(&self, area: Rect, window: (i32, i32)) -> View<'_> {
        let (target, m) = self.ready.as_ref()?;
        if *target != visible(area, window)? {
            return None;
        }
        let [x, y, w, h] = *target;
        let (a, b) = (area.x() + x as i32, area.y() + y as i32);
        let dst = Rect::new(a, b, w as u32, h as u32);
        Some((m, dst))
    }
}

impl Player {
    fn target(&self) -> Option<Region> {
        let m = self.media.as_ref()?;
        let (w, h) = m.source.photo_source?;
        let pic = &self.ui.picture;
        if !pic.native() || !pic.aligned() || pic.toned() || m.source.pages.1 > 1 {
            return None;
        }
        let film = zoom::area(self.ui.film?);
        let n = if self.ui.compare.active() { 2 } else { 1 };
        let window = (film.width() as i32 / n, film.height() as i32);
        visible(pic.area(window, w as f64 / h as f64), window)
    }

    pub(super) fn tile_tick(&mut self) {
        let request = (self.target(), self.list.get(self.idx));
        let (Some(target), Some(path)) = request else {
            self.ui.tiles.reset();
            return;
        };
        self.ui.tiles.request(target, path);
        if let Err(e) = self.ui.tiles.poll(target) {
            self.ui.tiles.reset();
            self.ui.picture.fit();
            self.msg = format!("Showing preview · {e}");
        }
    }
}

#[test]
fn panning_arms_one_detail_deadline_and_reset_clears_it() {
    let mut tiles = Tiles::default();
    assert_eq!(tiles.deadline(), None);
    tiles.requested = Some(([0, 0, 1, 1], Instant::now() - SETTLE));
    assert_eq!(tiles.deadline(), Some(Duration::ZERO));
    tiles.reset();
    assert_eq!(tiles.deadline(), None);
}

#[test]
fn native_detail_is_bounded_and_tracks_the_visible_pixels() {
    let r = Rect::new(-340, -50, 13100, 14000);
    assert_eq!(visible(r, (800, 550)), Some([340, 50, 800, 550]));
    assert_eq!(visible(r, (8000, 5200)), Some([2292, 602, 4096, 4096]));
    let r = Rect::new(50, 30, 300, 200);
    assert_eq!(visible(r, (800, 550)), Some([0, 0, 300, 200]));
}
