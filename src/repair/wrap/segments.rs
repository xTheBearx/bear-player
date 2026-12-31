//! Split damaged timelines, verify picture settings and rebase tracks in each clip.
use super::*;
/// Size of pictures and the unit that has it.
type Look = ([usize; 2], Vec<u8>);
fn describe_sets(t: &mut Track, look: &Option<Look>) {
    if let Some((_, s)) = look {
        t.private = [&[0, 0, 0, 1], &s[..]].concat()
    }
}
/// Whether a unit holds pictures.
fn slice(codec: &Codec, unit: &[u8]) -> bool {
    unit.first().is_some_and(|b| match codec {
        Codec::Avc => matches!(b & 31, 1..=5),
        _ => b >> 1 & 63 < 32,
    })
}
/// The rows of pictures that decode without a fault.
fn whole(input: &mut Input, t: &Track, list: Vec<Packet>) -> Option<Vec<Vec<Packet>>> {
    let mut out: Vec<Vec<Packet>> = vec![];
    let mut viewer = None;
    let mut key = f64::MIN;
    for p in list {
        index::active()?;
        if viewer.is_none() && p.key {
            viewer = clips::Viewer::new(t);
            key = p.time;
            out.push(vec![])
        }
        let Some(v) = &mut viewer else { continue };
        let data = t.data(input, &p)?;
        // The first picture may be followed by some that need earlier ones.
        let kind = |u: &&[u8]| u.first().is_some_and(|b| matches!(b >> 1 & 63, 8 | 9));
        let skipped = t.codec == Codec::Hevc && units(&data, 0).any(|u| kind(&u));
        let slices = units(&data, 0).filter(|u| slice(&t.codec, u)).count();
        let old = v.slices();
        let good = v.intact(&data);
        if good && v.slices() - old == slices {
            out.last_mut()?.push(p)
        } else if p.time >= key && !(skipped && out.last()?.len() < 2) {
            viewer = None
        }
    }
    out.retain(|r| !r.is_empty());
    Some(out)
}

fn appearance(input: &mut Input, t: &Track, codes: bool, p: &Packet) -> Option<Look> {
    match t.codec {
        Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Jpeg if p.key => {
            return Some((sample::size(&t.codec, &t.data(input, p)?)?, vec![]));
        }
        Codec::Mpeg => (),
        Codec::Mpeg4(Flavour::Mpeg4(_)) if p.key => {
            return Some((volume(&t.data(input, p)?)?, vec![]));
        }
        _ if codes => (),
        _ => return None,
    }
    if !p.key {
        return None;
    }
    let b = t.data(input, p)?;
    let mut list = units(&b, 0);
    list.find_map(|u| Some((sample::area(&t.codec, u)?, u.to_vec())))
}
type Pieces = (Vec<Vec<Packet>>, Vec<Option<Look>>);
fn drop_partial(parts: &mut [Vec<Packet>], t: &Track, shape: Shape) -> Option<()> {
    // The one before may lack its end.
    if t.joined.is_some() || shape == Shape::MpegStream {
        parts.last_mut()?.pop();
    }
    Some(())
}
fn uses_start_codes(t: &Track) -> bool {
    matches!(t.codec, Codec::Avc | Codec::Hevc) && frames::nal_size(t) == 0
}
fn divide(input: &mut Input, t: &Track, shape: Shape, last: bool) -> Option<Pieces> {
    // Settings among the pictures change where another file begins.
    let codes = uses_start_codes(t);
    let mut parts: Vec<Vec<Packet>> = vec![vec![]];
    let mut looks: Vec<Option<Look>> = vec![None];
    let mut before = f64::NAN;
    for p in &t.packets {
        // Times jump where stretches of other files meet.
        let jump = (p.time - before).abs() > 10.;
        let new = appearance(input, t, codes, p);
        let old = looks.last()?;
        let other = matches!((&new, old), (Some(a), Some(b)) if a.0 != b.0);
        if (p.broken || jump || other) && !parts.last()?.is_empty() {
            drop_partial(&mut parts, t, shape)?;
            parts.push(vec![]);
            looks.push(None)
        }
        if new.is_some() {
            *looks.last_mut()? = new
        }
        before = p.time;
        parts.last_mut()?.push(*p)
    }
    if t.joined.is_some() && !last || shape == Shape::MpegStream {
        parts.last_mut()?.pop();
    }

    Some((parts, looks))
}
fn verify(input: &mut Input, t: &mut Track, (parts, looks): Pieces) -> Option<Pieces> {
    let (mut all, mut seen) = (vec![], vec![]);
    for (part, look) in parts.into_iter().zip(looks) {
        describe_sets(t, &look);
        for row in whole(input, t, part)? {
            all.push(row);
            seen.push(look.clone())
        }
    }

    Some((all, seen))
}
fn within(l: &Layout, main: Option<usize>, a: f64, b: f64) -> Vec<Vec<Packet>> {
    let list = |(i, t): (usize, &Track)| {
        let near = |p: &&Packet| {
            let half = p.length as f64 / 2.;
            Some(i) != main && t.codec.audio() && p.time + half >= a && p.time + half < b
        };
        let shift = |p: &Packet| Packet {
            time: (p.time - a).max(0.),
            ..*p
        };
        single(t.packets.iter().filter(near).map(shift).collect())
    };
    l.tracks.iter().enumerate().map(list).collect()
}
fn audio_only(l: &Layout) -> Clip {
    let all = || l.tracks.iter().flat_map(|t| &t.packets);
    let first = all().map(|p| p.time).fold(f64::MAX, f64::min);
    let end = all().map(|p| p.time + p.length as f64).fold(0., f64::max);
    Clip {
        lists: within(l, None, first, end + 1.),
        length: end - first,
        size: [0; 2],
    }
}
struct Window<'a> {
    main: usize,
    layout: &'a Layout,
    shape: Shape,
    step: f64,
}
impl<'a> Window<'a> {
    fn new(l: &'a Layout, main: usize, shape: Shape) -> Self {
        let t = &l.tracks[main];
        Self {
            main,
            layout: l,
            shape,
            step: if t.fps > 0. { 1. / t.fps } else { 0.04 },
        }
    }

    fn clip(
        &self,
        input: &mut Input,
        t: &Track,
        part: &[Packet],
        look: Option<Look>,
    ) -> Option<Clip> {
        let step = self.step;
        let mut list = clips::trim(input, t, part)?;
        let seen = clips::Viewer::new(t).and_then(|mut v| {
            v.intact(&t.data(input, &list[0])?);
            Some(v.size())
        });
        if matches!(self.shape, Shape::Transport(_) | Shape::Program) {
            close(&mut list, step)
        }
        let first = list[0].time;
        let long = |p: &Packet| if p.length > 0. { p.length as f64 } else { step };
        let end = list.iter().map(|p| p.time + long(p)).fold(first, f64::max);
        let mut lists = within(self.layout, Some(self.main), first, end);
        for p in &mut list {
            p.time -= first
        }
        lists[self.main] = list;
        Some(Clip {
            lists,
            length: end - first,
            size: look.map(|l| l.0).or(seen).unwrap_or(t.size),
        })
    }
}
/// Cut a stretch where something is missing and leave out what cannot be
/// shown.
pub(super) fn cut(input: &mut Input, l: &Layout, shape: Shape, last: bool) -> Option<Vec<Clip>> {
    let visible = |t: &Track| shows(t) && !t.packets.is_empty();
    let main = l.tracks.iter().position(visible);
    let Some(main) = main else {
        return Some(vec![audio_only(l)]);
    };
    let t = &l.tracks[main];
    let window = Window::new(l, main, shape);
    // Settings among the pictures change where another file begins.
    let codes = uses_start_codes(t);

    let (mut parts, mut looks) = divide(input, t, shape, last)?;
    let mut out = vec![];
    let mut own = t.clone();
    own.packets.clear();
    let t = &mut own;
    // Nothing but the pictures themselves shows damage in streams.
    if matches!(shape, Shape::AvcStream | Shape::HevcStream) {
        (parts, looks) = verify(input, t, (parts, looks))?;
    }
    for (part, look) in parts.into_iter().zip(looks) {
        index::active()?;
        if codes {
            describe_sets(t, &look)
        }
        out.extend(window.clip(input, t, &part, look));
    }
    Some(out)
}
