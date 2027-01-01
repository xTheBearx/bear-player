//! Rebuild missing chunks, synchronize tracks and prepare packets for decoding.
use super::*;
impl Reader {
    pub(super) fn finish(mut self, input: &mut Input) -> Option<Layout> {
        self.restore_index(input);
        self.duration();
        let Self {
            mut layout,
            states,
            end,
            chunks,
            lost,
            ..
        } = self;
        spread(&mut layout, &lost, end);
        if layout.expected > end + 1 {
            layout.truncated(end, layout.expected)
        }
        for ((t, s), chunks) in layout.tracks.iter_mut().zip(&states).zip(chunks) {
            finish_track(input, t, s, chunks)?;
        }
        let tapes = layout.tracks.iter().filter(|t| t.tag == "iavs");
        let sound: Option<Vec<_>> = tapes.map(|t| dv::voices(input, t)).collect();
        layout.tracks.extend(sound?.into_iter().flatten());
        layout.origin = layout.damaged.then_some(0.);
        layout
            .tracks
            .iter()
            .any(|t| !t.packets.is_empty())
            .then_some(layout)
    }

    fn restore_index(&mut self, input: &mut Input) {
        let places = self.places;
        // The index still knows the chunks that are missing. With fewer than were
        // found it is that of another file.
        if self.layout.damaged
            && let Some(at) = places[1]
            && (at >> 44) as usize >= self.seen
            && let Some(found) = indexed(input, &mut self.layout, &mut self.states, (places[0], at))
        {
            self.chunks = found;
            self.lost.clear()
        }
    }
    fn duration(&mut self) {
        let Self {
            layout,
            frames,
            states,
            end,
            ..
        } = self;
        let (frames, end) = (*frames, *end);
        let expected = layout.expected;
        if frames > 0
            && let Some(s) = states
                .iter()
                .zip(&layout.tracks)
                .find(|(_, t)| t.codec.video())
        {
            let total = frames.max(s.0.length) as f64 * s.0.scale / s.0.rate;
            if expected > end + 1 || layout.damaged {
                layout.duration = total
            }
        }
    }
}
fn finish_track(
    input: &mut Input,
    t: &mut Track,
    s: &State,
    chunks: Vec<(u64, u64, u32)>,
) -> Option<()> {
    let framed = matches!(t.codec, Codec::Mpa | Codec::Dolby | Codec::Dts)
        || t.codec == Codec::Aac && t.private.len() < 2;
    if framed {
        t.joined = Some(Joined::Chunks(chunks));
        let times: Vec<_> = t.packets.iter().map(|p| (p.time, p.broken)).collect();
        frames::sound(input, t, &times, s.size > 0)?
    } else if matches!(
        t.codec,
        Codec::Avc
            | Codec::Hevc
            | Codec::Vvc
            | Codec::Mpeg
            | Codec::Vp8
            | Codec::Vp6(_)
            | Codec::Vp9
            | Codec::Av1
            | Codec::Vc1
            | Codec::Mpeg4(_)
    ) {
        frames::order(input, t)?
    }

    Some(())
}
fn place(t: &Track, at: u64) -> usize {
    t.packets.partition_point(|p| p.pos < at)
}
fn runs(layout: &Layout, lost: &[(u64, u64)], end: u64) -> Vec<(u64, u64, f64)> {
    // Runs of data with their time in every track.
    let starts = [0].into_iter().chain(lost.iter().map(|l| l.1));
    let ends = lost.iter().map(|l| l.0).chain([end]);
    starts
        .zip(ends)
        .map(|(a, b)| {
            let time = |t: &Track| {
                let p = &t.packets[place(t, a)..place(t, b)];
                p.last()
                    .map_or(0., |l| l.time + l.length as f64 - p[0].time)
            };
            (a, b, layout.tracks.iter().map(time).fold(0., f64::max))
        })
        .collect()
}
fn advance(layout: &mut Layout, a: u64, b: u64, clock: f64) {
    for t in &mut layout.tracks {
        let part = place(t, a)..place(t, b);
        let part = &mut t.packets[part];
        let Some(first) = part.first().map(|p| p.time) else {
            continue;
        };
        for p in part {
            p.time += clock - first
        }
    }
}
/// Without an index only the size of a missing part tells how long it was.
/// Move what follows it by that time, all tracks together.
fn spread(layout: &mut Layout, lost: &[(u64, u64)], end: u64) {
    let runs = runs(layout, lost, end);
    let missing: u64 = lost.iter().map(|l| l.1 - l.0).sum();
    let known: f64 = runs.iter().map(|r| r.2).sum();
    if missing == 0 || known <= 0. {
        return;
    }
    let rate = if layout.duration > known {
        (layout.duration - known) / missing as f64
    } else {
        known / runs.iter().map(|r| r.1 - r.0).sum::<u64>().max(1) as f64
    };
    let mut clock = 0.;
    for (k, &(a, b, length)) in runs.iter().enumerate() {
        if k > 0 {
            clock += (lost[k - 1].1 - lost[k - 1].0) as f64 * rate;

            advance(layout, a, b, clock);
        }
        clock += length
    }
    if layout.duration == 0. {
        layout.duration = clock
    }
}
