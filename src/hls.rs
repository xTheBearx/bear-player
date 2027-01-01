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
fn unsupported(line: &str) -> bool {
    line.starts_with("#EXT-X-KEY:") && !line[11..].split(',').any(|a| a == "METHOD=NONE")
        || line.starts_with("#EXT-X-BYTERANGE")
        || line == "#EXT-X-DISCONTINUITY"
        || line.starts_with("#EXT-X-GAP")
}
impl Playlist {
    fn new() -> Self {
        Self {
            paths: vec![],
            sequence: 0,
            ended: false,
            target: 4.,
            map: None,
        }
    }
    fn directive(&mut self, url: &str, line: &str) -> Result<(), Error> {
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            self.sequence = v.parse().map_err(|_| "Invalid HLS sequence")?
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            self.target = v
                .parse::<u32>()
                .map_err(|_| "Invalid segment duration")?
                .clamp(1, 120) as f64
        } else if line == "#EXT-X-ENDLIST" {
            self.ended = true
        } else if let Some(map) = line.strip_prefix("#EXT-X-MAP:URI=\"") {
            let uri = map
                .strip_suffix('"')
                .filter(|s| !s.contains('"'))
                .ok_or("Unsupported HLS map")?;
            if !self.paths.is_empty() {
                return Err("Changing HLS initialization map".into());
            }
            self.map = Some(resolve(url, uri)?)
        } else if unsupported(line) {
            return Err("Unsupported HLS encryption, byte range, gap or discontinuity".into());
        }
        Ok(())
    }
}
type Variants = Vec<(u64, String)>;
fn load(url: &str) -> Result<(Playlist, Variants), Error> {
    let mut b = vec![];
    Transfer::copy(url, &mut b, 4 << 20)?;
    let text = std::str::from_utf8(&b).map_err(|_| "Invalid HLS encoding")?;
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("Expected HLS playlist".into());
    }
    parse_playlist(url, text)
}
fn parse_playlist(url: &str, text: &str) -> Result<(Playlist, Variants), Error> {
    let mut p = Playlist::new();
    let mut variants = Vec::new();
    let mut next = None;
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attr = |name: &str| v.split(',').find_map(|a| a.strip_prefix(name));
            let rate = attr("BANDWIDTH=")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            next = Some((rate, attr("RESOLUTION=")))
        } else if line.starts_with('#') {
            p.directive(url, line)?;
        } else if !line.is_empty() {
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
    Ok((p, aligned(variants)))
}
fn aligned(mut variants: Vec<(u64, Option<&str>, String)>) -> Variants {
    variants.sort_by_key(|e| e.0);
    let size = variants.first().and_then(|x| x.1);
    variants
        .into_iter()
        .filter(|e| e.1 == size)
        .map(|(r, _, u)| (r, u))
        .collect()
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
    fn transfer(&self, file: &mut File, path: &str) -> Result<(u64, f64), Error> {
        let mut limit = self.limit;
        if let Some(map) = &self.playlist.map {
            limit -= Transfer::copy(map, file, limit)?
        }
        let now = Instant::now();
        let n = Transfer::copy(path, file, limit)?;
        Ok((n, now.elapsed().as_secs_f64()))
    }
    fn advance(&mut self, n: u64, elapsed: f64) -> Result<(), Error> {
        self.next = self
            .playlist
            .sequence
            .max(self.next)
            .checked_add(1)
            .ok_or("HLS sequence overflow")?;
        let choice = select(&self.variants, n, elapsed);
        if choice != self.selected
            && let Ok((alt, _)) = load(&self.variants[choice].1)
            && alt.sequence <= self.next
            && self.next - alt.sequence < alt.paths.len() as u64
        {
            self.selected = choice;
            self.playlist = alt
        }

        Ok(())
    }
    fn fetch(&mut self, file: &mut File) -> Result<bool, Error> {
        let start = Instant::now();
        loop {
            let i = self.next.saturating_sub(self.playlist.sequence);
            if let Some(path) = self.playlist.paths.get(i as usize) {
                let (n, elapsed) = self.transfer(file, path)?;
                self.advance(n, elapsed)?;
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
fn download(playlist: Playlist, file: &mut File, limit: u64) -> Result<(), Error> {
    let mut left = limit;
    if let Some(map) = playlist.map {
        left -= Transfer::copy(&map, file, left)?
    }
    for path in playlist.paths {
        left -= Transfer::copy(&path, file, left)?
    }
    Ok(())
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
    download(playlist, file, limit)?;
    Ok(None)
}
impl Media {
    fn segment_format(&self) -> (usize, usize, u32, bool, bool) {
        (
            self.w,
            self.h,
            self.rate,
            self.samples.is_empty(),
            self.frames.is_empty(),
        )
    }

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
        let format = self.segment_format();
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
                    if new.segment_format() != format || (new.fps - fps).abs() > 0.01 {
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

#[test]
fn variant_choices_keep_only_the_base_resolution_in_bandwidth_order() {
    let base = "https://example.org/live/list.m3u8";
    let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=30,RESOLUTION=20x10\nhigh\n\
 #EXT-X-STREAM-INF:BANDWIDTH=20,RESOLUTION=40x20\nother\n\
 #EXT-X-STREAM-INF:BANDWIDTH=10,RESOLUTION=20x10\nlow";
    let (_, v) = parse_playlist(base, text).unwrap();
    assert_eq!(
        v,
        vec![
            (10, "https://example.org/live/low".into()),
            (30, "https://example.org/live/high".into())
        ]
    );
    assert!(parse_playlist(base, "#EXTM3U\nclip\n#EXT-X-MAP:URI=\"init\"").is_err());
}
