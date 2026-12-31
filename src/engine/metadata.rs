//! Load covers, slides and sidecar metadata for playback and previews.

use super::*;

/// Recognize stills from the decoded image, even without an extension.
pub(super) fn slide_time(m: &mut Media, path: &std::path::Path, seconds: f64) -> bool {
    let legacy = matches!(
        extension(path).as_str(),
        "bmp" | "gif" | "png" | "jpg" | "jpeg"
    );
    let image = m.photo.is_some() || legacy;
    let still = image && m.frames.len() == 1 && !m.is_streaming();
    if still {
        m.timeline = Default::default();
        m.fps = 1. / seconds;
    }
    still
}
pub(super) fn prepare(mut m: Media, job: &Request) -> OpenResult {
    let still = slide_time(&mut m, &job.path, job.slide);
    let mut state = Playback::new(m)?;
    state.still = still;
    if state.audio && !state.video {
        state.art = embedded_cover(&job.path).or_else(|| {
            if bear_player::network::remote(&job.path) || crate::antivirus::enabled() {
                return None;
            }
            cover_files(&job.path).find_map(|p| read_cover(bear_player::system::open(&p).ok()?))
        });
    }
    state.replay = crate::dsp::replay_db(&job.path).unwrap_or(0.);
    Ok(extras(state, &job.path))
}
pub(super) fn extras(mut state: Playback, source: &std::path::Path) -> Playback {
    static FALLBACK: std::sync::OnceLock<Option<Arc<Font>>> = std::sync::OnceLock::new();
    if let Some(f) = FALLBACK.get_or_init(|| {
        for path in std::env::var_os("BEAR_SUBTITLE_FONT")
            .map(PathBuf::from)
            .into_iter()
            .chain([
                PathBuf::from("C:/Windows/Fonts/arial.ttf"),
                PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"),
            ])
        {
            if let Ok(raw) = fs::read(path)
                && let Some(font) = Font::from_bytes(raw)
            {
                return Some(Arc::new(font));
            }
        }
        None
    }) {
        state.fonts.push(f.clone());
    }
    let path = source.with_extension("chapters");
    if let Ok(s) = bear_player::system::read_text(&path, (1 << 20) - 1) {
        state.chapters.extend(bear_player::chapters::sidecar(&s));
    }
    state.sort_chapters();
    state
}
pub(crate) fn for_preview(path: &std::path::Path) -> OpenResult {
    let job = Request {
        slide: 5.,
        cancel: Arc::default(),
        path: path.to_owned(),
        track: 0,
        reply: mpsc::channel().0,
    };
    isolated::load(&job, &Mutex::default(), false)
}
pub(super) fn read_cover(file: fs::File) -> Option<Art> {
    use std::io::Read;
    let mut data = Vec::new();
    file.take((8 << 20) + 1).read_to_end(&mut data).ok()?;
    if data.len() > 8 << 20 {
        return None;
    }
    image(&data)
}
fn image(bytes: &[u8]) -> Option<Art> {
    if !bytes.starts_with(b"\x89PNG")
        && !bytes.starts_with(&[255, 216, 255])
        && !bytes.starts_with(b"BM")
    {
        return None;
    }
    let mut m = Media::decode(bytes)?;
    Some(Art {
        w: m.w,
        h: m.h,
        data: m.frames.pop()?,
    })
}
pub(super) fn embedded_cover(path: &std::path::Path) -> Option<Art> {
    use std::io::Read;
    let mut f = bear_player::system::MediaFile::open(path).ok()?;
    let mut head = [0; 10];
    if f.read_exact(&mut head).is_ok() && (head.starts_with(b"ID3") || head.starts_with(b"fLaC")) {
        let mut data = head.to_vec();
        let limit = if head.starts_with(b"ID3") {
            head[6..]
                .iter()
                .fold(0u64, |a, &v| 128 * a + (v & 127) as u64)
        } else {
            4 << 20
        };
        f.take(limit.min(8 << 20)).read_to_end(&mut data).ok()?;
        let offset = if head.starts_with(b"ID3") {
            data.windows(4).position(|s| s == b"APIC")
        } else {
            Some(4)
        };
        if let Some(n) = offset
            && let Some(i) = data[n..]
                .windows(3)
                .position(|s| s == [255, 216, 255] || s == b"\x89PN")
            && let Some(art) = image(&data[n + i..])
        {
            return Some(art);
        }
    }
    None
}
pub(super) fn cover_files(path: &std::path::Path) -> impl Iterator<Item = PathBuf> + '_ {
    [
        "cover.jpg",
        "cover.png",
        "folder.jpg",
        "folder.png",
        "cover.bmp",
        "Folder.jpg",
    ]
    .into_iter()
    .map(|name| path.with_file_name(name))
    .filter(|file| {
        file.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 8 << 20)
    })
}
