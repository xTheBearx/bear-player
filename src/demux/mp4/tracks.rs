//! MP4 track identities, timing, edit lists and chapter references.
use super::*;
/// Shape of the pixels from the matrices of a track and of the movie, which
/// may scale the two directions differently.
fn stretch(track: &[u8], movie: &[u8]) -> Option<f64> {
    let matrix = |h: &[u8], at: usize| -> Option<[f64; 4]> {
        let m = h.get(if h.first()? == &1 { at + 12 } else { at }..)?;
        let v = |at| be(m, at).map(|v| v as i32 as f64 / 65536.);
        Some([v(0)?, v(4)?, v(12)?, v(16)?])
    };
    let [a, b, c, d] = matrix(track, 40)?;
    let [e, f, g, h] = matrix(movie, 36).unwrap_or([1., 0., 0., 1.]);
    let across = (a * e + b * g).hypot(a * f + b * h);
    let down = (c * e + d * g).hypot(c * f + d * h);
    let v = across / down;
    (v.is_finite() && (v - 1.).abs() > 0.01).then_some(v)
}

fn header(layout: &mut Layout, b: &[u8]) -> f64 {
    layout.chapters = chapters::mp4(b).unwrap_or_default();
    let header = atom(b, b"mvhd").unwrap_or_default();
    let clock = |h: &[u8]| {
        let new = h.first() == Some(&1);
        let scale = be(h, if new { 20 } else { 12 }).filter(|&s| s > 0)?;
        let n = if new { long(h, 24)? } else { be(h, 16)? as u64 };
        Some((scale as f64, n as f64 / scale as f64))
    };
    let (scale, duration) = clock(header).unwrap_or((1000., 0.));
    if duration < 1e7 {
        layout.duration = duration
    }
    details(layout, b);

    scale
}
fn chapter_refs(track: &[u8], refs: &mut Vec<usize>) {
    for (_, r) in atoms(track).filter(|(k, _)| *k == b"tref") {
        if let Some(c) = atom(r, b"chap") {
            refs.extend(c.as_chunks::<4>().0.iter().map(|v| number(v) as usize))
        }
    }
}
fn identify(t: &mut Track, s: &mut State, track: &[u8], b: &[u8]) {
    let id = atom(track, b"tkhd")
        .and_then(|h| be(h, if h.first() == Some(&1) { 20 } else { 12 }))
        .unwrap_or(0);
    s.id = id;
    if t.shape.is_none() {
        let header = atom(b, b"mvhd").unwrap_or_default();
        t.shape = atom(track, b"tkhd").and_then(|h| stretch(h, header))
    }
    if let Some(e) = atom(b, b"mvex").and_then(|e| {
        atoms(e)
            .filter(|(k, _)| *k == b"trex")
            .find(|(_, d)| be(d, 4) == Some(id))
    }) {
        s.extends = [
            be(e.1, 12).unwrap_or(0),
            be(e.1, 16).unwrap_or(0),
            be(e.1, 20).unwrap_or(0),
        ]
    }
}
fn trim(b: &[u8], s: &State, t: &mut Track, fragmented: bool) {
    let priming = priming(b).filter(|_| t.codec == Codec::Aac && s.shift == 0.);
    if let Some((skip, padding)) = priming {
        let rate = t.rate.max(1) as f64;
        t.skip = skip as f64 / rate;
        for p in &mut t.packets {
            p.time -= t.skip
        }
        // The padding can be longer than a packet.
        if let Some(p) = t.packets.last().filter(|_| !fragmented) {
            t.end = p.time + p.length as f64 - padding as f64 / rate
        }
    }
}
struct Movie<'a> {
    b: &'a [u8],
    scale: f64,
    fragmented: bool,
}
impl Movie<'_> {
    fn timing(&self, track: &[u8], s: &mut State, t: &mut Track) -> bool {
        let (scale, fragmented) = (self.scale, self.fragmented);
        let table = atom(track, b"mdia")
            .and_then(|m| atom(m, b"minf"))
            .and_then(|m| atom(m, b"stbl"));

        let damaged = if let Some(table) = table {
            samples(t, s, table).is_none() && !fragmented
        } else {
            false
        };
        if let Some(edits) = atom(track, b"edts").and_then(|e| atom(e, b"elst")) {
            limits(t, s, edits, scale);
            if fragmented {
                // The edit list was written before the fragments.
                t.end = f64::INFINITY
            }
        }
        // Fragments without a time of their own follow the samples here.
        if let Some(times) = table.and_then(|t| atom(t, b"stts")) {
            let count = be(times, 4).unwrap_or(0);
            let runs = times.get(8..).unwrap_or_default().as_chunks::<8>().0.iter();
            s.clock = runs
                .take(count)
                .map(|r| number(&r[..4]).saturating_mul(number(&r[4..])))
                .fold(0, u64::saturating_add)
        }

        damaged
    }
}
pub(super) fn movie(
    layout: &mut Layout,
    b: &[u8],
    states: &mut Vec<State>,
    fragmented: bool,
) -> Option<()> {
    let scale = header(layout, b);
    let film = Movie {
        b,
        scale,
        fragmented,
    };
    let mut refs = vec![];
    for (_, track) in atoms(b).filter(|(k, _)| *k == b"trak") {
        chapter_refs(track, &mut refs);
        let Some((mut t, mut s)) = describe(track, scale) else {
            continue;
        };

        identify(&mut t, &mut s, track, film.b);
        layout.damaged |= film.timing(track, &mut s, &mut t);
        trim(b, &s, &mut t, fragmented);
        layout.tracks.push(t);
        states.push(s);
    }

    mark_chapters(layout, states, &refs);
    (!layout.tracks.is_empty()).then_some(())
}

fn mark_chapters(layout: &mut Layout, states: &[State], refs: &[usize]) {
    // Chapter titles kept as a text track are not subtitles.
    for (t, s) in layout.tracks.iter_mut().zip(states.iter()) {
        if refs.contains(&s.id) && !t.codec.video() {
            t.codec = Codec::Other("Chapters".into())
        } else if refs.contains(&s.id) {
            t.codec = Codec::Other("Chapter pictures".into())
        }
    }
}
