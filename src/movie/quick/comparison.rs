//! Compare timestamps and content of early and complete playback.

use super::*;

impl Media {
    pub(super) fn late(&mut self) -> &mut Option<Receiver<Box<Media>>> {
        match (&mut self.movie, &mut self.stream) {
            (Some(a), _) => &mut a.quick.as_mut().unwrap().whole,
            (_, Some(s)) => asf::late(s.wmv_mut().unwrap()),
            _ => unreachable!(),
        }
    }
}
pub(super) fn picture_sum(b: &[u8]) -> u64 {
    b.iter()
        .fold(7u64, |a, &v| a.wrapping_mul(31).wrapping_add(v as u64))
}
pub(super) fn sample_offset(m: &Media, whole: &Media, sample: i64) -> i64 {
    if let (Some(a), Some(b)) = (&whole.stream, &m.stream) {
        return -asf::offset(a.wmv().unwrap(), b.wmv().unwrap());
    }
    let find = |m: &Media, place: Option<(u64, u64)>| {
        let a = m.movie.as_ref()?;
        let e = a.audio.as_ref()?;
        let t = &a.layout.tracks[e.track];
        let i = match place {
            Some(place) => t.packets.partition_point(|p| t.place(p) < place),
            None => {
                let after = e.starts.partition_point(|&s| s <= sample);
                after.saturating_sub(1)
            }
        };
        Some((t.place(t.packets.get(i)?), *e.starts.get(i)?))
    };
    let known = find(m, None);
    known.map_or(0, |(place, start)| {
        find(whole, Some(place)).unwrap().1 - start
    })
}

pub(super) fn count_frames(whole: &Media) -> (usize, bool) {
    match (&whole.movie, &whole.stream) {
        (Some(a), _) => (a.frame_count(), a.audio.is_some()),
        (_, s) => {
            let v = s.as_ref().unwrap().wmv().unwrap();
            (v.count(), asf::audible(v))
        }
    }
}
