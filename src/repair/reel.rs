// The pictures of a sample, decoded with one set of parameters after the other
// to find out which of them fits.
use super::{clips::Viewer, guess::Video, sample::Sample};
use crate::{demux::Codec, index};

pub struct Reel {
    codec: Codec,
    /// What pictures need, and their data. Zero stands for pictures without
    /// references, one for those with one list of them, two for two lists.
    list: Vec<(usize, Vec<u8>)>,
}
type Sets = Vec<Vec<u8>>;
impl Reel {
    /// `look` tells the rank of a slice, whether it is the first one of its
    /// picture, and whether decoding can begin there.
    pub fn new(
        sample: &Sample,
        codec: &Codec,
        look: impl Fn(&[u8]) -> Option<(usize, bool, bool)>,
    ) -> Self {
        let mut list: Vec<(usize, Vec<u8>)> = vec![];
        for u in &sample.units {
            let Some((rank, leads, key)) = look(&u.data) else {
                continue;
            };
            if leads {
                if list.is_empty() && !key {
                    continue;
                }
                list.push((rank, vec![]))
            }
            let Some(p) = list.last_mut() else { continue };
            p.1.extend((u.data.len() as u32).to_be_bytes());
            p.1.extend(&u.data);
            // A frame can have slices of several kinds.
            p.0 = p.0.max(rank)
        }
        Self {
            codec: codec.clone(),
            list,
        }
    }
    pub fn count(&self, rank: usize) -> usize {
        self.list.iter().filter(|p| p.0 == rank).count()
    }
    fn viewer(&self, sets: Sets) -> Option<Viewer> {
        let video = Video {
            codec: self.codec.clone(),
            sets,
            fps: None,
            origin: String::new(),
            inferred: None,
        };
        Viewer::new(&video.track()?)
    }
    /// Share of the first pictures of a rank that end where they should.
    fn score(&self, sets: Sets, rank: usize, limit: usize) -> f64 {
        let Some(mut v) = self.viewer(sets) else {
            return 0.;
        };
        let (mut good, mut count) = (0, 0);
        for (k, data) in &self.list {
            if index::active().is_none() {
                break;
            }
            // Pictures that need more do not matter for others.
            if *k > rank {
                continue;
            }
            let fine = v.intact(data);
            if *k == rank {
                good += fine as usize;
                count += 1;
                // Nothing fits after some failures.
                if count == limit || count == 2 && good == 0 {
                    break;
                }
            }
        }
        good as f64 / count.max(1) as f64
    }
    /// The first of several plans that decodes pictures of a rank, or the
    /// best one.
    pub fn choose<P: Clone + Sync>(
        &self,
        plans: Vec<P>,
        sets: impl Fn(&P) -> Sets + Sync,
        rank: usize,
    ) -> Option<P> {
        let test = |_: &mut (), i: usize| match self.score(sets(&plans[i]), rank, 10) {
            v if v > 0.95 => Ok(()),
            v => Err(v),
        };
        match index::race(plans.len(), index::threads(), || (), test) {
            Ok((i, ())) => Some(plans[i].clone()),
            Err(list) => {
                let best: Vec<_> = list.iter().map(|v| v.unwrap_or(0.)).collect();
                let best = best.into_iter().enumerate();
                // The first one if several are as good.
                let (i, v) = best.rev().max_by(|a, b| a.1.total_cmp(&b.1))?;
                (v > 0.6).then(|| plans[i].clone())
            }
        }
    }
    /// How much blocks stand out in the first pictures of this many samples.
    fn rough(&self, sets: Sets, size: usize) -> Option<f64> {
        let mut v = self.viewer(sets)?;
        let (mut sum, mut count) = (0., 0);
        let mut bad = 0;
        // Large pictures tell as much in less time.
        let limit = ((160 * 3600 * 256) / size.max(1)).clamp(12, 48);
        for (_, data) in self.list.iter().take(limit) {
            index::active()?;
            bad += !v.intact(data) as usize;
            let (a, n) = v.rough();
            sum += a;
            count += n
        }
        (count > bad * 10).then_some(sum / count as f64)
    }
    /// The plan that leaves the smoothest pictures, or the first one if they
    /// are alike.
    pub fn smoothest<P: Clone + Sync>(
        &self,
        plans: Vec<P>,
        sets: impl Fn(&P) -> Sets + Sync,
        size: usize,
    ) -> Option<P> {
        let work = |_: &mut (), i: usize| self.rough(sets(&plans[i]), size);
        let list = index::share(plans.len(), index::threads(), || (), work)?;
        let Some(first) = *list.first()? else {
            return plans.into_iter().next();
        };
        let rated = list
            .iter()
            .enumerate()
            .filter_map(|(i, v)| Some((i, (*v)?)));
        let (i, best) = rated.min_by(|a, b| a.1.total_cmp(&b.1))?;
        let i = if best < first - 0.002 { i } else { 0 };
        Some(plans[i].clone())
    }
}
