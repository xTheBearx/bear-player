// Select container readers and configure picture decoding for Media.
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
        self.picture_sized(data.into(), (depth, chroma), signal, (self.w, self.h))
    }
    /// Leave pictures unconverted that this card can convert. `Planes::read`
    /// tells how they are stored.
    pub fn keep_planes(&mut self, card: color::Card) {
        self.card = card
    }
    /// Let a graphics card decode the video if it can. The processor takes
    /// over where it cannot.
    pub fn decode_on_card(&mut self, on: bool) {
        self.hardware.enabled = on
    }
    /// The graphics card that decodes the video now, if one does.
    pub fn decoding_device(&self) -> Option<String> {
        self.movie.as_ref()?.device()
    }
    /// Queue a picture whose size may differ from the first one's.
    pub(super) fn picture_sized(
        &mut self,
        mut data: std::borrow::Cow<[u8]>,
        (depth, chroma): (usize, color::Chroma),
        signal: color::Signal,
        (w, h): (usize, usize),
    ) -> Option<()> {
        self.native = Some((depth, chroma, signal));
        self.room()?;
        if native() {
            self.frames.push(data.into_owned());
            return Some(());
        }
        let planes = color::Planes::new(depth, chroma, signal, (w, h));
        if (w, h) == (self.w, self.h)
            && planes.fits(self.card)
            && let Some(tag) = planes.tag(data.len(), w, h)
        {
            data.to_mut().extend(tag);
            self.frames.push(data.into_owned());
            return Some(());
        }
        let mut rgb = signal.convert(&data, (w, h), depth, chroma)?;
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
        (depth, chroma): (usize, color::Chroma),
        signal: color::Signal,
    ) -> Option<()> {
        self.native = Some((depth, chroma, signal));
        let (width, height) = (self.w, self.h);
        if (w, h) == (width, height) || NATIVE.load(std::sync::atomic::Ordering::Relaxed) {
            return self.picture(data, depth, chroma, signal);
        }
        self.room()?;
        let rgb = signal.convert(data, (w, h), depth, chroma)?;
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
        let color = self.y4m_header(header)?;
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
    fn y4m_header<'a>(&mut self, header: &'a str) -> Option<&'a str> {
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
        Some(field('C').unwrap_or("420"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use color::{Basic, Card, Chroma, Planes, Signal};
    type Case = (usize, Chroma, Signal, Option<Basic>);
    #[test]
    fn planes_stay_only_where_they_can_be_drawn() {
        let signal = |matrix, full, transfer| Signal {
            matrix,
            full,
            transfer,
            ..Signal::default()
        };
        let cases = [
            (8, Chroma::C420, signal(6, false, 6), Some(Basic::Standard)),
            (8, Chroma::C420, signal(2, false, 2), Some(Basic::Standard)),
            (8, Chroma::C420, signal(1, false, 1), Some(Basic::High)),
            (8, Chroma::C420, signal(5, true, 1), Some(Basic::Full)),
            (8, Chroma::C420, signal(1, true, 1), None),
            (8, Chroma::C420, signal(1, false, 16), None),
            // These are as long as RGB without the tag.
            (8, Chroma::C444, signal(1, false, 1), None),
            (10, Chroma::C420, signal(9, false, 16), None),
            (10, Chroma::Mono, signal(9, false, 18), None),
            (12, Chroma::C422, signal(1, false, 1), None),
            (16, Chroma::Rgb, signal(0, true, 1), None),
        ];
        let sizes = [(6, 4), (5, 4), (6, 3), (5, 3)];
        let all = sizes
            .iter()
            .flat_map(|s| cases.iter().map(move |c| (*s, *c)));
        for (size, case) in all {
            check(size, case);
        }
    }
    fn samples(depth: usize, n: usize) -> Vec<u8> {
        (0..n * if depth == 8 { 1 } else { 2 })
            .map(|i| {
                if depth == 8 || i % 2 == 0 {
                    40 + (3 * i % 150) as u8
                } else {
                    i as u8 % 3
                }
            })
            .collect()
    }
    fn check((w, h): (usize, usize), (depth, chroma, signal, basic): Case) {
        // SDL has no odd sizes.
        let basic = basic.filter(|_| (w, h) == (6, 4));
        let mut m = Media {
            w,
            h,
            ..Media::default()
        };
        let n = chroma.samples(w, h);
        let data = samples(depth, n);
        let rgb = signal.convert(&data, (w, h), depth, chroma).unwrap();
        for card in [Card::Nothing, Card::Fixed, Card::Any] {
            m.frames.clear();
            m.keep_planes(card);
            m.picture(&data, depth, chroma, signal).unwrap();
            let planes = Planes::read(&m.frames[0], w, h);
            let kept = card == Card::Any || card == Card::Fixed && basic.is_some();
            assert_eq!(planes.is_some(), kept, "{signal:?}");
            let shown = planes.map_or(m.frames[0].clone(), |p| {
                let expected = Planes::new(depth, chroma, signal, (w, h));
                assert_eq!((p.basic(), p), (basic, expected));
                p.rgb(&m.frames[0], w, h).unwrap()
            });
            assert_eq!(shown, rgb);
            let Some(p) = planes.filter(|_| signal.transfer < 16) else {
                continue;
            };
            verify_recipe((w, h), p, &data, &rgb);
        }
    }
    fn verify_recipe((w, h): (usize, usize), p: Planes, data: &[u8], rgb: &[u8]) {
        // The numbers for a program give the same.
        let recipe = p.recipe();
        let list = p.list(w, h);
        for i in 0..w * h {
            let s: Vec<f32> = (0..3)
                .map(|k| {
                    let (at, line, _) = *list.get(k).unwrap_or(&list[0]);
                    let (x, y) = if k == 0 { (1, 1) } else { p.factors() };
                    let at = at + (i / w / y * line + i % w / x) * p.sample();
                    if p.sample() == 1 {
                        data[at] as f32 / 255.
                    } else {
                        u16::from_le_bytes([data[at], data[at + 1]]) as f32 / 65535.
                    }
                })
                .collect();
            for (k, r) in recipe.rows.iter().enumerate() {
                let v = r[0] * s[0] + r[1] * s[1] + r[2] * s[2] + r[3];
                let v = v.clamp(0., 1.) * 255.;
                assert!((v - rgb[3 * i + k] as f32).abs() < 1.6, "{p:?} {i} {k} {v}")
            }
        }
    }

    #[test]
    fn y4m_keeps_field_order_and_accepts_a_header_without_frames() {
        let mut m = Media::default();
        m.y4m(b"YUV4MPEG2 W3 H2 F50:1 Ib C420 XCOLORRANGE=FULL\n")
            .unwrap();
        assert_eq!((m.w, m.h, m.fps, m.first_field), (3, 2, 50., Some(1)));
        assert!(m.signal.full && m.frames.is_empty());
        assert!(m.y4m(b"YUV4MPEG2 W3 H2 F0:1 Ib C420\n").is_none());
    }
}
