//! Validate packet mappings and move active playback onto an expanded index.
use super::*;
impl Ear {
    fn adopt(&mut self, new: Option<Ear>, at: Option<usize>, rate: u32) {
        match new {
            Some(b) => {
                self.track = b.track;
                self.cursor = at.map_or(usize::MAX, |at| self.cursor.saturating_add(at));
                // The sound goes on where it is.
                let i = self.starts.len().saturating_sub(1);
                let by = at.map_or(0, |at| self.starts[i] - b.starts[at + i]);
                let by = if by.abs() < rate as i64 / 16 { by } else { 0 };
                self.starts = b.starts.iter().map(|s| s + by).collect();
                self.counts = b.counts;
                self.total = b.total.saturating_add_signed(by as isize)
            }
            None => {
                self.starts.clear();
                self.counts.clear();
                self.total = 0;
                self.cursor = usize::MAX
            }
        }
    }
}

impl View {
    /// Shift buffered pictures and work in flight onto the complete index.
    fn rebase(&mut self, film: &Track, at: usize, by: isize) {
        let applied = |packet: usize| film.changes.partition_point(|c| c.0 < packet);
        let to = |i: usize| i.wrapping_add_signed(by);
        self.cursor += at;
        self.next += at;
        for f in &mut self.flights {
            f.packet += at;
            f.applied = applied(f.packet)
        }
        self.applied = applied(self.next);
        self.shown = self.shown.map(to);
        self.pending = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|(i, p)| (to(i), p))
            .collect();
        self.failed = self.failed.iter().map(|&i| to(i)).collect();
    }

    fn move_to(
        &mut self,
        film: &Track,
        moved: Option<(usize, isize)>,
        m: &Media,
        timeline: &Timeline,
    ) -> isize {
        if let Some((at, by)) = moved {
            self.rebase(film, at, by);
            by
        } else {
            // Begin anew at the picture for the same time.
            let from = self.shown.unwrap_or(0);
            let time = m.timeline.start(from, m.fps);
            self.started = false;
            self.shown = None;
            self.flights.clear();
            self.pending.clear();
            self.failed.clear();
            timeline.frame(time + 1e-6, m.fps) as isize - from as isize
        }
    }

    fn install_order(&mut self, n: &mut Self) {
        for (old, new) in [
            (&mut self.ranks, &mut n.ranks),
            (&mut self.places, &mut n.places),
            (&mut self.keys, &mut n.keys),
        ] {
            std::mem::swap(old, new)
        }
        self.lost = std::mem::take(&mut n.lost);
        self.track = n.track;
    }
}

fn packet_offset(old: &Track, new: &Track) -> Option<usize> {
    let first = old.place(old.packets.first()?);
    let at = new.packets.partition_point(|p| new.place(p) < first);
    let same = new.packets.len() >= at + old.packets.len()
        && (old.packets.iter().zip(&new.packets[at..])).all(|(a, b)| old.place(a) == new.place(b));
    same.then_some(at)
}

fn rank_shift(old: &[u32], new: &[u32], safe: usize) -> Option<isize> {
    let known = old.iter().enumerate();
    let mut by = None;
    for (i, &rank) in known {
        let now = new[i];
        // Pictures in front of a key picture can be shown if the ones
        // before it are known.
        if rank != NONE && now == NONE {
            return None;
        }
        if rank != NONE && (rank as usize) < safe {
            let d = now as isize - rank as isize;
            if *by.get_or_insert(d) != d {
                return None;
            }
        }
    }
    Some(by.unwrap_or(0))
}

struct Mapping {
    video: Option<(usize, isize)>,
    audio: Option<usize>,
}

impl Movie {
    fn mapping(&self, new: &Movie, seek: bool) -> Option<Mapping> {
        let (Some(v), Some(n)) = (&self.video, &new.video) else {
            return None;
        };
        let id = |a: &Self, track: usize| a.layout.tracks[track].id;
        let sound = |a: &Self| a.audio.as_ref().map(|e| id(a, e.track));
        let (heard, hears) = (self.audio.as_ref().map(|a| a.track), sound(new));
        let known = heard.map(|i| self.layout.tracks[i].id);
        if self.layout.tracks[v.track].id != id(new, n.track) || hears.is_some() && hears != known {
            return None;
        }
        // Where the known packets are among the new ones.
        let film = &new.layout.tracks[n.track];

        let video = packet_offset(&self.layout.tracks[v.track], film)
            .filter(|_| !seek)
            .and_then(|at| {
                let safe = v.places.len().saturating_sub(MARGIN);
                let by = rank_shift(&v.ranks, &n.ranks[at..], safe)?;
                Some((at, by))
            });
        let audio = heard.and_then(|a| {
            let new = &new.layout.tracks[new.audio.as_ref()?.track];
            packet_offset(&self.layout.tracks[a], new).filter(|_| !seek)
        });

        Some(Mapping { video, audio })
    }

    fn install_layout(&mut self, new: &mut Movie) {
        self.layout = std::mem::take(&mut new.layout);
        self.input = std::mem::replace(&mut new.input, nothing());
        self.captions = std::mem::take(&mut new.captions);
        self.tolerant = new.tolerant;
        self.missing = std::mem::take(&mut new.missing);
        self.notice = new.notice.take();
    }

    /// Go on with other packets. Returns how many places the pictures have
    /// moved, or nothing if they do not fit.
    pub(super) fn adopt(&mut self, m: &mut Media, other: &mut Media, seek: bool) -> Option<isize> {
        let new = other.movie.as_mut()?;
        let mapping = self.mapping(new, seek)?;
        let v = self.video.as_mut()?;
        if let (Some((_, by)), Some(i)) = (mapping.video, v.shown) {
            let now = other.timeline.start(i.saturating_add_signed(by), m.fps);
            if (now - m.timeline.start(i, m.fps)).abs() > 0.1 {
                // The clock starts again somewhere before this picture.
                return None;
            }
        }
        let mut n = new.video.take()?;
        let film = &new.layout.tracks[n.track];
        let shift = v.move_to(film, mapping.video, m, &other.timeline);
        v.install_order(&mut n);
        if let Some(a) = &mut self.audio {
            a.adopt(new.audio.take(), mapping.audio, m.rate);
            if seek {
                m.samples.clear()
            }
        }
        self.install_layout(new);
        m.recovery |= other.recovery;
        m.timeline = std::mem::take(&mut other.timeline);
        if !self.layout.open {
            m.fps = other.fps
        }
        Some(shift)
    }
}

#[test]
fn buffered_frames_need_a_consistent_shift_and_must_stay_visible() {
    let old = [NONE, 0, 1, 2];
    assert_eq!(rank_shift(&old, &[3, 4, 5, 6], 3), Some(4));
    assert_eq!(rank_shift(&old, &[3, 4, 6, 5], 3), None);
    assert_eq!(rank_shift(&old, &[3, 4, 6, 5], 1), Some(4));
    assert_eq!(rank_shift(&old, &[3, 4, 5, NONE], 1), None);
    assert_eq!(rank_shift(&[2, 3], &[0, 1], 4), Some(-2));
}
