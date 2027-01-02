//! Save contact sheets and frame images and schedule seek previews.

use super::*;
use std::{
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
};
const PREVIEW_DELAY: Duration = Duration::from_millis(180);

pub struct Tile {
    pub data: Vec<u8>,
    pub time: f64,
    pub sides: Option<[Vec<u8>; 2]>,
}

/// Preview and contact-sheet readers follow the same policy as playback.
/// A failed worker must never trigger a second attempt in the UI process.
enum Preview {
    Isolated(Box<Playback>),
    Direct(Box<Media>),
}
// Reopening a URL would start a second download just by hovering. A DVD
// title needs multiple files and cannot use the single-file preview worker.
fn local_preview(path: &Path) -> bool {
    !bear_player::network::remote(path) && !matches!(extension(path).as_str(), "dvd" | "ifo")
}
impl Preview {
    fn open(path: &Path) -> Result<Self, String> {
        if engine::isolated::enabled() {
            if !local_preview(path) {
                return Err("Previews and contact sheets require a single local file".into());
            }
            let playback = engine::for_preview(path)?;
            if !playback.source.video || playback.source.live {
                return Err("A preview needs a seekable video or image".into());
            }
            return Ok(Self::Isolated(Box::new(playback)));
        }
        if crate::antivirus::enabled() {
            if bear_player::network::remote(path) {
                return Err("Scanning requires a complete local file".into());
            }
            crate::antivirus::checked_file(path, &std::sync::atomic::AtomicBool::new(false))?;
        }
        Ok(Self::Direct(Box::new(Media::playback_soon(path, 0)?)))
    }
    fn duration(&self) -> f64 {
        match self {
            Self::Isolated(m) => m.duration(),
            Self::Direct(m) => m.duration(),
        }
    }
    fn frame(&mut self, t: f64) -> Result<(&[u8], usize, usize), String> {
        match self {
            Self::Isolated(m) => {
                let start = Instant::now();
                m.seek(t);
                while !m.poll(t)? {
                    if start.elapsed() >= crate::isolation::STEP {
                        return Err("Timed out waiting for a preview frame".into());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                if m.output.planes.is_some() {
                    return Err("Expected an RGB preview".into());
                }
                let frame = m.output.frames.first().ok_or("No frame")?;
                Ok((frame, m.source.w, m.source.h))
            }
            Self::Direct(m) => {
                m.reach(t)?;
                let index = m.timeline.frame(t, m.fps);
                m.prepare(index)?;
                let offset = index
                    .saturating_sub(m.origin())
                    .min(m.frames.len().saturating_sub(1));
                Ok((m.frames.get(offset).ok_or("No frame")?, m.w, m.h))
            }
        }
    }
}

fn tile(m: &mut Preview, t: f64, width: usize, height: usize) -> Result<Vec<u8>, String> {
    let (frame, source_w, source_h) = m.frame(t)?;
    if frame.is_empty()
        || source_w
            .checked_mul(source_h)
            .and_then(|n| n.checked_mul(3))
            != Some(frame.len())
    {
        return Err("Unexpected preview size".into());
    }
    let scale = (width as f64 / source_w as f64).min(height as f64 / source_h as f64);
    let w = ((source_w as f64 * scale) as usize).clamp(1, width);
    let h = ((source_h as f64 * scale) as usize).clamp(1, height);
    let mut out = vec![0; width * height * 3];
    for y in 0..h {
        for x in 0..w {
            let i = 3 * ((y * source_h / h) * source_w + x * source_w / w);
            let j = 3 * ((y + (height - h) / 2) * width + x + (width - w) / 2);
            out[j..j + 3].copy_from_slice(&frame[i..i + 3]);
        }
    }
    Ok(out)
}
struct Snapshot {
    size: (usize, usize),
    data: Vec<u8>,
    photo: Option<bear_player::Photo>,
}
impl Snapshot {
    fn video(w: usize, h: usize, data: Vec<u8>) -> Self {
        Self {
            size: (w, h),
            data,
            photo: None,
        }
    }

    fn frame(p: &Player, m: &Playback) -> Self {
        let raw = &m.output.frames[0];
        if let Some(photo) = &m.output.photo {
            // Export the original oriented image, never the UI matte.
            let data = if photo.depth > 8 { vec![] } else { raw.clone() };
            return Self {
                data,
                size: (m.source.w, m.source.h),
                photo: Some(photo.clone()),
            };
        }
        let rgb = m
            .output
            .planes
            .and_then(|planes| planes.rgb(raw, m.source.w, m.source.h));
        let raw = match &rgb {
            Some(rgb) => rgb,
            None => p.ui.adaptive.pixels(raw),
        };
        let (data, w, h) = p.ui.picture.still(m.source.w, m.source.h, raw);
        Self::video(w, h, data)
    }

    fn save(self, path: &Path, kind: &str) -> Result<String, String> {
        let Self { size, data, photo } = self;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let name = path.with_file_name(format!(
            "{}-{kind}-{stamp}.png",
            path.file_stem().unwrap_or_default().to_string_lossy()
        ));
        let f = fs::File::create_new(&name).map_err(|e| e.to_string())?;
        let write = match &photo {
            Some(p) => bear_player::png::encode_photo(f, size, &data, p),
            None => bear_player::png::encode(f, size.0, size.1, &data),
        };
        if let Err(e) = write {
            let _ = fs::remove_file(name);
            return Err(e.to_string());
        }
        Ok(format!("Saved {}", name.display()))
    }
}
fn sheet(path: &Path) -> Result<String, String> {
    let mut m = Preview::open(path)?;
    let mut pixels = vec![0; 1280 * 540 * 3];
    for i in 0..12 {
        let t = m.duration() * (i as f64 + 0.5) / 12.;
        let data = tile(&mut m, t, 320, 180)?;
        for (y, row) in data.as_chunks::<960>().0.iter().enumerate() {
            let at = 3 * ((i / 4 * 180 + y) * 1280 + i % 4 * 320);
            pixels[at..at + 960].copy_from_slice(row)
        }
    }
    Snapshot::video(1280, 540, pixels).save(path, "sheet")
}
struct Pending {
    index: usize,
    result: Receiver<Result<Tile, String>>,
}
#[derive(Default)]
pub(super) struct Capture {
    export: Option<Receiver<Result<String, String>>>,
    preview: Option<Pending>,
    failed: Option<usize>,
    pub tile: Option<Tile>,
    requested: Option<(usize, Instant)>,
}
impl Capture {
    pub(super) fn deadline(&self) -> Option<Duration> {
        let (index, since) = self.requested?;
        if self.preview.is_some() || self.tile.is_some() || self.failed == Some(index) {
            return None;
        }
        Some(PREVIEW_DELAY.saturating_sub(since.elapsed()))
    }

    pub fn clear_preview(&mut self) {
        self.tile = None;
        self.preview = None;
        self.failed = None;
        self.requested = None;
    }

    // True when a finished request leaves us ready to consider another one.
    fn poll_preview(&mut self, index: usize, t: f64, message: &mut String) -> bool {
        let Some(pending) = &self.preview else {
            return true;
        };
        match pending.result.try_recv() {
            Ok(Ok(tile)) => {
                if tile.time == t {
                    self.tile = Some(tile);
                    crate::wake::invalidate();
                }
                self.preview = None
            }
            Err(TryRecvError::Empty) => return false,
            error => {
                // Do not relaunch a failed decoder repeatedly while the
                // pointer is still hovering over the same frame.
                if pending.index == index {
                    self.failed = Some(index);
                    *message = match error {
                        Ok(Err(e)) => format!("Preview unavailable · {e}"),
                        _ => "Preview interrupted".into(),
                    };
                }
                self.preview = None;
                return false;
            }
        }

        true
    }
}
type Export = Box<dyn FnOnce(&Path) -> Result<String, String> + Send>;

fn export_job(p: &Player, m: &Playback, contact: bool) -> Export {
    if contact {
        return Box::new(sheet);
    }
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(frame) = m.output.direct.clone() {
        let (w, h) = (m.source.w, m.source.h);
        return Box::new(move |path| {
            let rgb = frame.rgb().ok_or("Cannot read GPU frame")?;
            Snapshot::video(w, h, rgb).save(path, "frame")
        });
    }
    let snapshot = Snapshot::frame(p, m);
    Box::new(move |path| snapshot.save(path, "frame"))
}

impl Player {
    pub(super) fn can_export_frame(&self) -> bool {
        self.ui.capture.export.is_none()
            && self.list.get(self.idx).is_some()
            && self
                .media
                .as_ref()
                .is_some_and(|m| !m.output.frames.is_empty())
    }

    pub(super) fn export(&mut self, contact: bool) {
        if self.ui.capture.export.is_some() {
            self.msg = "Export already running".into();
            return;
        }
        let Some(m) = self.media.as_ref().filter(|m| !m.output.frames.is_empty()) else {
            self.msg = "Wait for video".into();
            return;
        };
        let path = self.list[self.idx].clone();
        let save = export_job(self, m, contact);
        match job::spawn("PNG export", move || save(&path)) {
            Ok(rx) => {
                self.ui.capture.export = Some(rx);
                self.msg = "Saving PNG…".into();
            }
            Err(e) => self.msg = format!("PNG export failed · {e}"),
        }
    }

    fn poll_export(&mut self) {
        if let Some(result) = job::take(&mut self.ui.capture.export) {
            self.msg = match result {
                Ok(Ok(path)) => path,
                Ok(Err(e)) => format!("PNG export failed · {e}"),
                Err(_) => "Export interrupted".into(),
            };
        }
    }
    fn preview_position(&self, w: i32, h: i32) -> Option<f64> {
        let (x, y) = self.ui.mouse;
        let (left, width, top) = self.ui.track;
        if self.ui.hidden
            || self.ui.menu.is_some()
            || self.ui.scrub
            || w < 260
            || h < 300
            || !(top..top + 28).contains(&y)
            || !(left..left + width).contains(&x)
        {
            return None;
        }
        Some((x - left) as f64 / width as f64)
    }

    fn preview_target(&self, w: i32, h: i32) -> Option<(usize, f64)> {
        let position = self.preview_position(w, h)?;
        let m = self
            .media
            .as_ref()
            .filter(|m| m.source.video && !m.source.still)?;
        let path = self.list.get(self.idx)?;
        if engine::isolated::enabled() && !local_preview(path) {
            return None;
        }
        let t = position * m.duration();
        // The timeline may not reach that far yet.
        let index = (t * m.source.fps) as usize;
        Some((index, t))
    }
    pub(super) fn update_capture(&mut self, w: i32, h: i32) {
        self.poll_export();
        let Some((index, t)) = self.preview_target(w, h) else {
            let cap = &mut self.ui.capture;
            cap.tile = None;
            cap.failed = None;
            cap.requested = None;
            return;
        };
        let cap = &mut self.ui.capture;
        if cap.requested.is_none_or(|(n, _)| n != index) {
            cap.requested = Some((index, Instant::now()));
            cap.failed = None;
            cap.tile = None;
        }
        if !cap.poll_preview(index, t, &mut self.msg) {
            return;
        }
        if cap.deadline() == Some(Duration::ZERO) {
            self.request_strip(index, t, w);
        }
    }

    fn request_strip(&mut self, index: usize, t: f64, w: i32) {
        let cap = &mut self.ui.capture;
        let path = self.list[self.idx].clone();
        let task = job::spawn("seek preview", move || {
            Preview::open(&path).and_then(|mut media| {
                let data = tile(&mut media, t, 224, 126)?;
                let sides = if w >= 520 {
                    neighbours(&mut media, t)
                } else {
                    None
                };
                Ok(Tile {
                    time: t,
                    data,
                    sides,
                })
            })
        });
        match task {
            Ok(result) => cap.preview = Some(Pending { index, result }),
            Err(e) => {
                cap.failed = Some(index);
                self.msg = format!("Preview unavailable · {e}");
            }
        }
    }
}
fn neighbours(m: &mut Preview, t: f64) -> Option<[Vec<u8>; 2]> {
    let delta = (m.duration() / 120.).clamp(0.1, 3.);
    let end = (m.duration() - 0.001).max(0.);
    let before = tile(m, (t - delta).max(0.), 128, 72).ok()?;
    let after = tile(m, (t + delta).min(end), 128, 72).ok()?;
    Some([before, after])
}

#[test]
fn isolated_previews_require_a_single_local_file() {
    assert!(local_preview(Path::new("clip.mkv")));
    assert!(!local_preview(Path::new("https://example.org/clip.mp4")));
    assert!(!local_preview(Path::new("VIDEO_TS/VIDEO_TS.IFO")));
    assert!(!local_preview(Path::new("VIDEO_TS/VIDEO_TS.IFO/1.dvd")));
}
#[test]
fn contact_and_preview() {
    let dir = std::env::temp_dir().join(format!("bear-sheet-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("frames.y4m");
    let mut data = b"YUV4MPEG2 W2 H2 F25:1 Cmono\n".to_vec();
    for y in [16, 235] {
        data.extend_from_slice(b"FRAME\n");
        data.extend([y; 4]);
    }
    fs::write(&path, data).unwrap();
    {
        let mut m = Preview::open(&path).unwrap();
        assert_eq!(
            matches!(m, Preview::Isolated(_)),
            engine::isolated::enabled()
        );
        assert_eq!(tile(&mut m, 0.05, 2, 2).unwrap(), [255; 12]);
        assert_eq!(tile(&mut m, 0., 2, 2).unwrap(), [0; 12]);
    }
    sheet(&path).unwrap();
    assert!(
        fs::read_dir(&dir)
            .unwrap()
            .any(|p| p.unwrap().metadata().unwrap().len() > 2000000)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// Directory thumbnails always use the isolated reader, including when
/// compatibility mode allows direct decoding for explicitly opened files.
pub(super) fn thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    let ext = extension(path);
    if !local_preview(path) || !associations::image_extension(&ext) {
        return Err("Expected a local image".into());
    }
    #[cfg(test)]
    if !engine::isolated::enabled() {
        return Err("No test worker".into());
    }
    let media = engine::for_preview(path)?;
    if !media.source.video || media.source.live {
        return Err("Expected an image".into());
    }
    let mut preview = Preview::Isolated(Box::new(media));
    tile(&mut preview, 0., 160, 90)
}

#[test]
fn preview_deadline_ends_when_the_worker_takes_over() {
    let mut cap = Capture::default();
    assert_eq!(cap.deadline(), None);
    cap.requested = Some((4, Instant::now() - PREVIEW_DELAY));
    assert_eq!(cap.deadline(), Some(Duration::ZERO));
    let (send, result) = std::sync::mpsc::channel();
    cap.preview = Some(Pending { index: 4, result });
    assert_eq!(cap.deadline(), None);
    let tile = Tile {
        time: 1.,
        data: vec![2],
        sides: None,
    };
    send.send(Ok(tile)).unwrap();
    assert!(cap.poll_preview(4, 1., &mut String::new()));
    assert!(cap.preview.is_none() && cap.tile.is_some());
    assert!(crate::wake::take_invalid());
    assert_eq!(cap.deadline(), None);
    cap.clear_preview();
    assert_eq!(cap.deadline(), None);
}

#[test]
fn stale_preview_failure_does_not_block_current_frame() {
    let mut cap = Capture::default();
    let mut message = String::new();
    for index in [3, 4] {
        let (send, result) = std::sync::mpsc::channel();
        cap.preview = Some(Pending { index, result });
        assert!(!cap.poll_preview(4, 1., &mut message));
        assert!(cap.preview.is_some());
        send.send(Err("decode".into())).unwrap();
        assert!(!cap.poll_preview(4, 1., &mut message));
        assert!(cap.preview.is_none());
        assert_eq!(cap.failed, (index == 4).then_some(4));
        assert_eq!(message.is_empty(), index == 3);
    }
}
