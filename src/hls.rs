// RFC 8216. Switch only between aligned encodings with the same resolution.
// Keep at most one upcoming segment on disk in addition to the current one.
use super::*;
use std::time::Instant;
type Error = String;
struct Playlist {
    paths: Vec<String>,
    sequence: u64,
    ended: bool,
    target: f64,
    map: Option<String>,
}
type Variants = Vec<(u64, String)>;
fn load(url: &str) -> Result<(Playlist, Variants), Error> {
    let mut b = vec![];
    Transfer::copy(url, &mut b, 4 << 20)?;
    let text = std::str::from_utf8(&b).map_err(|_| "Invalid HLS encoding")?;
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("Expected HLS playlist".into());
    }
    let mut p = Playlist {
        paths: vec![],
        sequence: 0,
        ended: false,
        target: 4.,
        map: None,
    };
    let mut variants = Vec::new();
    let mut next = None;
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            p.sequence = v.parse().map_err(|_| "Invalid HLS sequence")?
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            p.target = v
                .parse::<u32>()
                .map_err(|_| "Invalid segment duration")?
                .clamp(1, 120) as f64
        } else if let Some(v) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attr = |name: &str| v.split(',').find_map(|a| a.strip_prefix(name));
            let rate = attr("BANDWIDTH=")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            next = Some((rate, attr("RESOLUTION=")))
        } else if line == "#EXT-X-ENDLIST" {
            p.ended = true
        } else if let Some(map) = line.strip_prefix("#EXT-X-MAP:URI=\"") {
            let uri = map
                .strip_suffix('"')
                .filter(|s| !s.contains('"'))
                .ok_or("Unsupported HLS map")?;
            if !p.paths.is_empty() {
                return Err("Changing HLS initialization map".into());
            }
            p.map = Some(resolve(url, uri)?)
        } else if line.starts_with("#EXT-X-KEY:")
            && !line[11..].split(',').any(|a| a == "METHOD=NONE")
            || line.starts_with("#EXT-X-BYTERANGE")
            || line == "#EXT-X-DISCONTINUITY"
            || line.starts_with("#EXT-X-GAP")
        {
            return Err("Unsupported HLS encryption, byte range, gap or discontinuity".into());
        } else if !line.is_empty() && !line.starts_with('#') {
            if p.paths.len() >= 10000 || variants.len() >= 128 {
                return Err("HLS playlist too large".into());
            }
            let path = resolve(url, line)?;
            if let Some((rate, size)) = next.take() {
                variants.push((rate, size, path))
            } else {
                p.paths.push(path)
            }
        }
    }
    variants.sort_by_key(|e| e.0);
    let size = variants.first().and_then(|x| x.1);
    let variants = variants
        .into_iter()
        .filter(|e| e.1 == size)
        .map(|(r, _, u)| (r, u))
        .collect();
    Ok((p, variants))
}
fn select(v: &Variants, bytes: u64, elapsed: f64) -> usize {
    let budget = (6. * bytes as f64 / elapsed.max(0.001)) as u64;
    v.iter().rposition(|e| e.0 <= budget).unwrap_or(0)
}
pub(crate) struct Live {
    variants: Variants,
    selected: usize,
    playlist: Playlist,
    next: u64,
    limit: u64,
}
impl Live {
    fn fetch(&mut self, file: &mut File) -> Result<bool, Error> {
        let start = Instant::now();
        loop {
            let i = self.next.saturating_sub(self.playlist.sequence);
            if let Some(path) = self.playlist.paths.get(i as usize) {
                let mut limit = self.limit;
                if let Some(map) = &self.playlist.map {
                    limit -= Transfer::copy(map, file, limit)?
                }
                let now = Instant::now();
                let n = Transfer::copy(path, file, limit)?;
                self.next = self
                    .playlist
                    .sequence
                    .max(self.next)
                    .checked_add(1)
                    .ok_or("HLS sequence overflow")?;
                let choice = select(&self.variants, n, now.elapsed().as_secs_f64());
                if choice != self.selected
                    && let Ok((alt, _)) = load(&self.variants[choice].1)
                    && alt.sequence <= self.next
                    && self.next - alt.sequence < alt.paths.len() as u64
                {
                    self.selected = choice;
                    self.playlist = alt
                }
                return Ok(true);
            }
            if self.playlist.ended {
                return Ok(false);
            }
            if start.elapsed().as_secs_f64() > self.playlist.target * 3. + 6. {
                return Err("Live playlist stopped advancing".into());
            }
            for _ in 0..(self.playlist.target * 5.).min(20.) as usize {
                index::active().ok_or("Stream closed")?;
                std::thread::sleep(Duration::from_millis(100));
            }
            self.playlist = load(&self.variants[self.selected].1)?.0;
        }
    }
}
pub(super) fn open(url: &str, file: &mut File, limit: u64) -> Result<Option<Live>, Error> {
    let (mut playlist, mut variants) = load(url)?;
    if variants.is_empty() {
        variants.push((0, url.into()))
    } else {
        playlist = load(&variants[0].1)?.0
    }
    if playlist.paths.is_empty() {
        return Err("Empty HLS playlist".into());
    }
    if !playlist.ended {
        let next = playlist
            .sequence
            .checked_add(playlist.paths.len().saturating_sub(3) as u64)
            .ok_or("HLS sequence overflow")?;
        let mut live = Live {
            variants,
            selected: 0,
            playlist,
            next,
            limit,
        };
        live.fetch(file)?;
        return Ok(Some(live));
    }
    let mut left = limit;
    if let Some(map) = playlist.map {
        left -= Transfer::copy(&map, file, left)?
    }
    for path in playlist.paths {
        left -= Transfer::copy(&path, file, left)?
    }
    Ok(None)
}
impl Media {
    /// Return whether this segment still owns a live HLS source.
    pub fn is_hls_live(&self) -> bool {
        self.hls.is_some()
    }
    /// Transfer the live source to a cancellable background fetch. Returns an
    /// error if there is no source or the thread cannot start. Joining yields
    /// the next segment with the source attached, `None` at end of stream, or
    /// an error on cancellation, transfer, decoding or format change.
    pub fn prefetch_hls(
        &mut self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<std::thread::JoinHandle<Result<Option<Media>, String>>, String> {
        let mut live = self.hls.take().ok_or("Missing live segment source")?;
        let format = (
            self.w,
            self.h,
            self.rate,
            self.samples.is_empty(),
            self.frames.is_empty(),
        );
        let fps = self.fps;
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .name("bear-segment".into())
            .spawn(move || {
                index::interruptible(cancel, || {
                    let (guard, mut file) = create()?;
                    if !live.fetch(&mut file)? {
                        return Ok(None);
                    }
                    drop(file);
                    let mut new = Media::playback(&guard.0)?;
                    if (
                        new.w,
                        new.h,
                        new.rate,
                        new.samples.is_empty(),
                        new.frames.is_empty(),
                    ) != format
                        || (new.fps - fps).abs() > 0.01
                    {
                        return Err("Live HLS format changed".into());
                    }
                    new.temporary = Some(guard);
                    new.hls = Some(live);
                    Ok(Some(new))
                })
            })
            .map_err(|e| e.to_string())
    }
    /// Count video frames in this segment, including indexed frames that have
    /// yet to be decoded.
    pub fn segment_frames(&self) -> usize {
        if let Some(m) = &self.movie {
            m.frame_count()
        } else {
            self.frames.len()
        }
    }
}
#[test]
fn throughput() {
    let variants = vec![(100000, "a".into()), (1000000, "b".into())];
    assert_eq!(select(&variants, 100000, 1.), 0);
    assert_eq!(select(&variants, 200000, 1.), 1);
}
