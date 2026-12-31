//! Carry opacity and original high-depth samples with each RGB picture.

use super::*;
use bear_player::{FrameInfo, Photo};

/// Keep native detail, directory pages and audio tracks mutually exclusive.
#[derive(Serialize, Deserialize)]
pub(super) enum Choice {
    Track(usize),
    Page(usize),
    Region([usize; 4]),
}

type OpenedMedia = (Result<Media, String>, Details);

impl Choice {
    pub(super) fn open(self, path: &Path) -> OpenedMedia {
        let mut opened = match self {
            Self::Page(page) => Media::playback_page(path, page),
            Self::Region(rect) => Media::playback_region(path, rect),
            Self::Track(track) => Media::playback_soon(path, track),
        };
        let details = bear_player::details(path, opened.as_mut().ok());
        (opened, details)
    }
}

type Message = Result<Start, String>;

pub(super) fn begin(job: &Request, path: &Path, more: bool) -> Message {
    let choice = match (job.page, job.region) {
        (Some(i), None) => Choice::Page(i),
        (None, Some(rect)) => Choice::Region(rect),
        (None, None) => Choice::Track(job.track),
        _ => return Err("Cannot combine page and region".into()),
    };
    Ok(Start::Media {
        name: path
            .file_name()
            .ok_or("No file name")?
            .to_string_lossy()
            .into_owned(),
        slide: job.slide,
        choice,
        rest: more,
    })
}

/// The worker declares depth once. A frame cannot change the queue budget.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub size: (usize, usize),
    pub depth: Option<u8>,
}

fn valid_pages(media: &Description) -> bool {
    let (page, pages) = media.pages;
    let photo = media.photo_depth.is_some();
    if page >= pages || pages > 65535 || pages > 1 && !photo {
        return false;
    }
    let Some((w, h)) = media.photo_source else {
        return true;
    };
    photo && w.min(h) > 0 && w.max(h) <= 65535 && w * h <= 1 << 28
}

fn valid_info(media: &Description) -> bool {
    let lines = &media.photo_info;
    let valid = |s: &String| s.len() <= 256 && !s.contains(char::is_control);
    lines.len() <= 6 && lines.iter().all(valid)
}

impl Layout {
    pub(super) fn new(media: &Description) -> ResultIo<Option<Self>> {
        let depth = media.photo_depth;
        if !valid_pages(media) || !valid_info(media) {
            return Err(bad());
        }
        let oversized = media.frame_bytes() > 512 << 20;
        if let Some(d) = depth
            && (!media.video || !(1..=16).contains(&d) || oversized)
        {
            return Err(bad());
        }
        Ok(media.video.then_some(Self {
            size: (media.w, media.h),
            depth,
        }))
    }

    pub(super) fn image(
        self,
        src: &mut dyn Read,
        card: Card,
        (index, field, inspector): ImageHeader,
    ) -> ResultIo<Image> {
        if index > i64::MAX as usize || field.is_some_and(|x| x > 1) {
            return Err(bad());
        }
        let info = inspector.map(|item| item.read(src)).transpose()?;
        let (pixels, planes) = read_picture(src, self.size, card)?;
        if planes.is_some() && self.depth.is_some() {
            return Err(bad());
        }
        Ok(Image {
            index,
            field,
            info,
            planes,
            photo: self.read_photo(src)?,
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
            #[cfg(any(windows, target_os = "linux"))]
            _slot: None,
            pixels,
        })
    }

    fn read_photo(self, src: &mut dyn Read) -> ResultIo<Option<Photo>> {
        let Some(depth) = self.depth else {
            return Ok(None);
        };
        let count = self.size.0 * self.size.1;
        let alpha = bytes(src, count)?;
        if !alpha.is_empty() && alpha.len() != count {
            return Err(bad());
        }
        let rgba16 = if depth > 8 {
            read_samples(src, count * 4)?
        } else {
            Arc::default()
        };
        Ok(Some(Photo {
            depth,
            alpha,
            rgba16,
        }))
    }
}

// Convert little-endian samples in fixed-size blocks, never a second
// full-size frame. Sizes are constrained by validate() before any pulls.
const BLOCK: usize = 8192;
fn read_samples(src: &mut dyn Read, n: usize) -> ResultIo<Arc<[u16]>> {
    let mut len = [0; 4];
    src.read_exact(&mut len)?;
    if u32::from_le_bytes(len) as usize != n * 2 {
        return Err(bad());
    }
    let mut rgba: Arc<[u16]> = std::iter::repeat_n(0, n).collect();
    let mut buf = [[0; 2]; BLOCK];
    for dst in Arc::get_mut(&mut rgba).unwrap().chunks_mut(BLOCK) {
        let block = &mut buf[..dst.len()];
        src.read_exact(block.as_flattened_mut())?;
        for (v, bytes) in dst.iter_mut().zip(block) {
            *v = u16::from_le_bytes(*bytes);
        }
    }
    Ok(rgba)
}

fn write_samples(out: &mut dyn Write, rgba: &[u16]) -> ResultIo<()> {
    if rgba.len() > MAX_PIXELS * 4 {
        return Err(bad());
    }
    out.write_all(&(rgba.len() as u32 * 2).to_le_bytes())?;
    let mut buf = [[0; 2]; BLOCK];
    for src in rgba.chunks(BLOCK) {
        let block = &mut buf[..src.len()];
        for (dst, v) in block.iter_mut().zip(src) {
            *dst = v.to_le_bytes();
        }
        out.write_all(block.as_flattened())?;
    }
    Ok(())
}

fn write_blocks(out: &mut dyn Write, info: &FrameInfo) -> ResultIo<()> {
    let mut buf = Vec::with_capacity(20 * info.blocks.len());
    for block in &info.blocks {
        buf.extend(block.qp.to_le_bytes());
        buf.push(block.large as u8);
        let [a, b] = block.motion;
        buf.push(a.is_some() as u8 | (b.is_some() as u8) << 1);
        for motion in block.motion {
            for v in motion.unwrap_or_default() {
                buf.extend(v.to_le_bytes())
            }
        }
    }
    write_bytes(out, &buf, 20 << 20)
}

pub(super) fn send_image(out: &mut dyn Write, im: Image) -> ResultIo<()> {
    if let Some(info) = im.info {
        write_blocks(out, &info)?;
    }
    write_bytes(out, &im.pixels, MAX_PICTURE)?;
    if let Some(photo) = im.photo {
        write_bytes(out, &photo.alpha, MAX_PIXELS)?;
        if photo.depth > 8 {
            write_samples(out, &photo.rgba16)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_layout_requires_video_and_a_known_depth() {
        let mut d = Description::new(&Media::default(), false);
        d.photo_depth = Some(8);
        assert!(Layout::new(&d).is_err());
        d.video = true;
        d.w = 2;
        d.h = 2;
        for depth in [0, 1, 8, 10, 12, 16, 17, 255] {
            d.photo_depth = Some(depth);
            assert_eq!(Layout::new(&d).is_ok(), (1..=16).contains(&depth));
        }
        d.photo_depth = Some(16);
        d.w = 8192;
        d.h = 8192;
        assert!(Layout::new(&d).is_err());
    }

    #[test]
    fn page_and_source_metadata_are_bounded_before_use() {
        let mut d = Description::new(&Media::default(), true);
        d.video = true;
        d.photo_depth = Some(8);
        d.pages = (1, 2);
        d.photo_source = Some((16320, 12240));
        d.photo_info = vec!["Camera".to_string()];
        assert!(Layout::new(&d).is_ok());
        for pages in [(1, 1), (0, 0), (0, usize::MAX)] {
            d.pages = pages;
            assert!(Layout::new(&d).is_err());
        }
        d.pages = (0, 1);
        for size in [(0, 2), (usize::MAX, 2), (65535, 65535)] {
            d.photo_source = Some(size);
            assert!(Layout::new(&d).is_err());
        }
        d.photo_source = None;
        let long = vec!["x".repeat(257)];
        for lines in [long, vec!["bad\n".into()], vec![String::new(); 7]] {
            d.photo_info = lines;
            assert!(Layout::new(&d).is_err());
        }
    }

    #[test]
    fn opacity_and_deep_samples_must_match_the_rgb_canvas() {
        let layout = Layout {
            size: (1, 2),
            depth: Some(12),
        };
        let read = |wire: &[u8]| layout.read_photo(&mut &wire[..]);
        let mut wire = vec![];
        write_bytes(&mut wire, &[35, 78], 2).unwrap();
        write_samples(&mut wire, &[0x1234; 8]).unwrap();
        let photo = read(&wire).unwrap().unwrap();
        assert_eq!(photo.alpha, [35, 78]);
        assert_eq!(photo.rgba16.as_ref(), [0x1234; 8]);

        for len in 0..wire.len() {
            assert!(read(&wire[..len]).is_err());
        }
        for (index, value) in [(0, 1), (0, 3), (6, 14), (6, 18)] {
            let mut data = wire.clone();
            data[index] = value;
            assert!(read(&data).is_err());
        }
    }

    #[test]
    fn deep_samples_cross_block_boundaries_in_little_endian() {
        let samples = (0..BLOCK * 2 + 4).map(|i| i as u16).collect::<Vec<_>>();
        let mut wire = vec![];
        write_samples(&mut wire, &samples).unwrap();
        assert_eq!(&wire[4..8], &[0, 0, 1, 0]);
        let copy = read_samples(&mut wire.as_slice(), samples.len()).unwrap();
        assert_eq!(copy.as_ref(), samples);
    }
}
