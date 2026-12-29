use super::*;
// Conformance checks compare decoder output before colour conversion.
static NATIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Store decoded planar samples in `Media::frames` instead of RGB pixels.
#[doc(hidden)]
pub fn native_pictures(on: bool) {
    NATIVE.store(on, std::sync::atomic::Ordering::Relaxed)
}
/// Whether pictures are delivered as decoded, whatever their size.
pub(crate) fn native() -> bool {
    NATIVE.load(std::sync::atomic::Ordering::Relaxed)
}
impl Media {
    pub(super) fn dimensions(&mut self, w: usize, h: usize, fps: f64) -> Option<()> {
        if w == 0
            || h == 0
            || w.max(h) > 16888
            || w * h > 1 << 26
            || !(0.001..=1000.).contains(&fps)
        {
            return None;
        }
        self.w = w;
        self.h = h;
        self.fps = fps;
        Some(())
    }
    pub(super) fn room(&self) -> Option<()> {
        ((self.frames.len() + 1) * self.w * self.h * 3 <= LIMIT).then_some(())
    }
    /// Queue one decoded planar picture for display.
    pub(super) fn picture(
        &mut self,
        data: &[u8],
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
    ) -> Option<()> {
        self.picture_sized(data, depth, chroma, signal, (self.w, self.h))
    }
    /// Whether pictures may stay as they were stored, see `planes`.
    pub fn keep_planes(&mut self, on: bool) {
        self.planar = on
    }
    /// The colours of the picture just decoded, unless it is RGB.
    pub fn planes(&self, picture: &[u8]) -> Option<color::Planes> {
        let (depth, chroma, signal) = self.native?;
        (picture.len() != self.w * self.h * 3)
            .then(|| signal.planes(depth, chroma))
            .flatten()
    }
    /// Queue a picture whose size may differ from the first one's.
    pub(super) fn picture_sized(
        &mut self,
        data: &[u8],
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
        (w, h): (usize, usize),
    ) -> Option<()> {
        self.native = Some((depth, chroma, signal));
        self.room()?;
        if native() {
            self.frames.push(data.to_vec());
            return Some(());
        }
        // A single pixel would be as long as its colours.
        if self.planar
            && (w, h) == (self.w, self.h)
            && w * h > 1
            && data.len() == chroma.samples(w, h)
            && signal.planes(depth, chroma).is_some()
        {
            self.frames.push(data.to_vec());
            return Some(());
        }
        let mut rgb = signal.convert(data, w, h, depth, chroma)?;
        if (w, h) != (self.w, self.h) {
            rgb = color::resize(&rgb, (w, h), (self.w, self.h))
        }
        self.frames.push(rgb);
        Some(())
    }
    /// Queue a picture whose size may differ from the size of the video, for
    /// streams that change their resolution.
    pub(super) fn sized_picture(
        &mut self,
        data: &[u8],
        (w, h): (usize, usize),
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
    ) -> Option<()> {
        self.native = Some((depth, chroma, signal));
        let (width, height) = (self.w, self.h);
        if (w, h) == (width, height) || NATIVE.load(std::sync::atomic::Ordering::Relaxed) {
            return self.picture(data, depth, chroma, signal);
        }
        self.room()?;
        let rgb = signal.convert(data, w, h, depth, chroma)?;
        let mut out = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let line = &rgb[y * h / height * w * 3..][..w * 3];
            for x in 0..width {
                out.extend_from_slice(&line[x * w / width * 3..][..3])
            }
        }
        self.frames.push(out);
        Some(())
    }
    pub(super) fn yuv(&mut self, b: &[u8], format: &[u8]) -> Option<usize> {
        let (chroma, depth) = layout(format)?;
        let len = chroma.samples(self.w, self.h) * if depth == 8 { 1 } else { 2 };
        self.picture(b.get(..len)?, depth, chroma, self.signal)?;
        // An alpha plane is of no use here.
        let more = usize::from(format.ends_with(b"alpha")) * self.w * self.h;
        Some(len + more)
    }
    pub(super) fn y4m(&mut self, b: &[u8]) -> Option<()> {
        fn line(b: &[u8]) -> Option<(&str, &[u8])> {
            let n = b.iter().take(4096).position(|&x| x == 10)?;
            Some((std::str::from_utf8(&b[..n]).ok()?, &b[n + 1..]))
        }
        let (header, mut rest) = line(b)?;
        let mut fields = header.split_ascii_whitespace();
        if fields.next()? != "YUV4MPEG2" {
            return None;
        }
        let field = |key: char| fields.clone().find_map(|s| s.strip_prefix(key));
        let (a, d) = field('F').unwrap_or("25:1").split_once(':')?;
        self.dimensions(
            field('W')?.parse().ok()?,
            field('H')?.parse().ok()?,
            a.parse::<f64>().ok()? / d.parse::<f64>().ok()?,
        )?;
        self.first_field = match field('I') {
            Some("t") => Some(0),
            Some("b") => Some(1),
            _ => None,
        };
        self.signal.full = fields.clone().any(|s| s == "XCOLORRANGE=FULL");
        let color = field('C').unwrap_or("420");
        while !rest.is_empty() {
            let (tag, data) = line(rest)?;
            if tag.split_whitespace().next()? != "FRAME" {
                return None;
            }
            // The last picture may be cut off.
            let Some(n) = self.yuv(data, color.as_bytes()) else {
                break;
            };
            rest = data.get(n..).unwrap_or(&[])
        }
        // A header alone describes the pictures of a stream.
        (!self.frames.is_empty() || b.len() == header.len() + 1).then_some(())
    }
}
pub(super) fn atoms(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let n = be(b, 0)?;
        let item = (b.get(4..8)?, b.get(8..n)?);
        b = &b[n..];
        Some(item)
    })
}
pub(super) fn atom<'a>(b: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    atoms(b).find(|(k, _)| *k == key).map(|(_, d)| d)
}
pub(super) fn vint(b: &mut &[u8], id: bool) -> Option<usize> {
    let n = b.first()?.leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    let mut value = if id {
        b[0] as usize
    } else {
        b[0] as usize & (255 >> n)
    };
    for &x in b.get(1..n)? {
        value = value * 256 + x as usize
    }
    *b = &b[n..];
    Some(value)
}
pub(super) fn elements(mut b: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    std::iter::from_fn(move || {
        let id = vint(&mut b, true)?;
        let n = vint(&mut b, false)?;
        let data = b.get(..n)?;
        b = &b[n..];
        Some((id, data))
    })
}
pub(super) fn element(b: &[u8], key: usize) -> Option<&[u8]> {
    elements(b).find(|(id, _)| *id == key).map(|(_, d)| d)
}
/// Chroma and depth of a YUV4MPEG colour space.
pub(super) fn layout(format: &[u8]) -> Option<(color::Chroma, usize)> {
    use color::Chroma::*;
    let text = std::str::from_utf8(format).ok()?;
    let split = text.find(|c: char| !c.is_ascii_digit());
    let (base, rest) = text.split_at(split.unwrap_or(text.len()));
    let chroma = match base {
        "420" => C420,
        "422" => C422,
        "440" => C440,
        "411" => C411,
        "410" => C410,
        "444" => C444,
        "" => Mono,
        _ => return None,
    };
    let depth = match rest {
        "" | "jpeg" | "mpeg2" | "paldv" | "alpha" | "mono" => 8,
        _ => {
            let depth = rest.strip_prefix(if chroma == Mono { "mono" } else { "p" });
            depth?.parse().ok()?
        }
    };
    (8..=16).contains(&depth).then_some((chroma, depth))
}
#[test]
fn planes_stay_only_where_they_can_be_drawn() {
    use color::{Chroma, Planes, Signal};
    let mut m = Media {
        w: 5,
        h: 3,
        ..Media::default()
    };
    let data: Vec<u8> = (0..5 * 3 + 2 * 3 * 2).map(|i| 40 + 5 * i).collect();
    let signal = |matrix, full, transfer| Signal {
        matrix,
        full,
        transfer,
        ..Signal::default()
    };
    for (signal, wanted) in [
        (signal(6, false, 6), Some(Planes::Standard)),
        (signal(2, false, 2), Some(Planes::Standard)),
        (signal(1, false, 1), Some(Planes::High)),
        (signal(5, true, 1), Some(Planes::Full)),
        (signal(1, true, 1), None),
        (signal(9, false, 14), None),
        (signal(1, false, 16), None),
    ] {
        for on in [false, true] {
            m.frames.clear();
            m.keep_planes(on);
            m.picture(&data, 8, Chroma::C420, signal).unwrap();
            let planes = m.planes(&m.frames[0]);
            assert_eq!(planes, wanted.filter(|_| on), "{signal:?}");
            let rgb = signal.convert(&data, 5, 3, 8, Chroma::C420).unwrap();
            let shown = planes.map_or(m.frames[0].clone(), |p| p.rgb(&data, 5, 3).unwrap());
            assert_eq!(shown, rgb)
        }
    }
}
