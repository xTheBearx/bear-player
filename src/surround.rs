//! Decoded sound: a stereo mix, and next to it the channels of the file where
//! it has more than two.
use std::ops::{Deref, DerefMut, Range};
/// Speakers in the order of WAVE files: front left and right, centre, low
/// frequencies, back left and right, side left and right.
pub const SPEAKERS: usize = 8;
/// One PCM frame in [`SPEAKERS`] order, with silence for unused positions.
pub type Full = [f32; SPEAKERS];
type Pair = [f32; 2];
/// The stereo mix of a moment, then its channels.
pub(crate) type Mixed = [f32; 2 + SPEAKERS];
/// Acts as the list of the stereo pairs.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Pcm {
    pairs: Vec<Pair>,
    /// Never longer than the pairs. What is missing at the end is only stereo.
    full: Vec<Full>,
}
/// Stereo sound for the front speakers.
pub fn front([l, r]: Pair) -> Full {
    [l, r, 0., 0., 0., 0., 0., 0.]
}
impl Pcm {
    /// Create empty PCM with room for at least `n` stereo sample frames.
    pub fn with_capacity(n: usize) -> Self {
        Vec::with_capacity(n).into()
    }
    /// Whether some of it has more than two channels.
    pub fn wide(&self) -> bool {
        !self.full.is_empty()
    }
    /// All channels of a moment, if it has more than two.
    pub fn full(&self, i: usize) -> Option<Full> {
        self.full.get(i).copied()
    }
    /// Count bytes of stored samples, excluding unused capacity.
    pub fn bytes(&self) -> usize {
        self.pairs.len() * 8 + self.full.len() * 32
    }
    /// Consume the buffer and return only the stereo mix.
    pub fn into_pairs(self) -> Vec<Pair> {
        self.pairs
    }
    fn fill(&mut self) {
        let known = self.full.len();
        self.full
            .extend(self.pairs[known..].iter().copied().map(front))
    }
    /// Append one stereo sample frame.
    pub fn push(&mut self, v: Pair) {
        self.pairs.push(v)
    }
    /// Append one stereo mix and its corresponding full speaker frame. Earlier
    /// stereo-only samples fill the front channels.
    pub fn push_full(&mut self, v: Pair, all: Full) {
        self.fill();
        self.pairs.push(v);
        self.full.push(all)
    }
    /// Copy the supplied stereo sample frames onto the end.
    pub fn extend_from_slice(&mut self, v: &[Pair]) {
        self.pairs.extend_from_slice(v)
    }
    /// Sound whose channels only count if there are more than two.
    pub(crate) fn add(&mut self, wide: bool, v: impl IntoIterator<Item = Mixed>) {
        let v = v.into_iter();
        // A whole file in memory keeps to its limit without them.
        if !wide || self.pairs.len() > crate::binary::LIMIT / 64 {
            self.pairs.extend(v.map(|x| [x[0], x[1]]));
            return;
        }
        self.fill();
        for x in v {
            self.pairs.push([x[0], x[1]]);
            self.full.push(x[2..].try_into().unwrap())
        }
    }
    /// Copy a half-open range of sample frames, preserving surround data.
    /// Returns `None` if the range is invalid.
    pub fn part(&self, range: Range<usize>) -> Option<Self> {
        let known = self.full.len();
        Some(Self {
            pairs: self.pairs.get(range.clone())?.to_vec(),
            full: self.full[range.start.min(known)..range.end.min(known)].to_vec(),
        })
    }
    /// Move all sample frames from `other` to the end of this buffer, leaving
    /// `other` empty.
    pub fn append(&mut self, other: &mut Self) {
        if other.wide() {
            self.fill();
            self.full.append(&mut other.full)
        }
        self.pairs.append(&mut other.pairs)
    }
    /// Discard all sample frames while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.pairs.clear();
        self.full.clear()
    }
    /// Keep at most the first `n` frames of both stereo and surround data.
    pub fn truncate(&mut self, n: usize) {
        self.pairs.truncate(n);
        self.full.truncate(n)
    }
    /// Cut off, or lengthen with silence.
    pub fn resize(&mut self, n: usize) {
        self.pairs.resize(n, [0.; 2]);
        self.full.truncate(n)
    }
    /// Remove the first `n` sample frames.
    ///
    /// # Panics
    ///
    /// Panics if `n` exceeds the number of stereo frames.
    pub fn remove_front(&mut self, n: usize) {
        self.pairs.drain(..n);
        self.full.drain(..n.min(self.full.len()));
    }
    /// Silence before everything else.
    pub fn delay(&mut self, n: usize) {
        self.pairs.splice(..0, std::iter::repeat_n([0.; 2], n));
        if self.wide() {
            self.full
                .splice(..0, std::iter::repeat_n([0.; SPEAKERS], n));
        }
    }
}
impl From<Vec<Pair>> for Pcm {
    fn from(pairs: Vec<Pair>) -> Self {
        Self {
            pairs,
            full: vec![],
        }
    }
}
impl Extend<Pair> for Pcm {
    fn extend<T: IntoIterator<Item = Pair>>(&mut self, v: T) {
        self.pairs.extend(v)
    }
}
impl<'a> IntoIterator for &'a Pcm {
    type Item = &'a Pair;
    type IntoIter = std::slice::Iter<'a, Pair>;
    fn into_iter(self) -> Self::IntoIter {
        self.pairs.iter()
    }
}
impl Deref for Pcm {
    type Target = [Pair];
    fn deref(&self) -> &[Pair] {
        &self.pairs
    }
}
impl DerefMut for Pcm {
    fn deref_mut(&mut self) -> &mut [Pair] {
        &mut self.pairs
    }
}
impl<const N: usize> PartialEq<[Pair; N]> for Pcm {
    fn eq(&self, other: &[Pair; N]) -> bool {
        self.pairs == other
    }
}
impl PartialEq<[Pair]> for Pcm {
    fn eq(&self, other: &[Pair]) -> bool {
        self.pairs == other
    }
}
impl PartialEq<Vec<Pair>> for Pcm {
    fn eq(&self, other: &Vec<Pair>) -> bool {
        self.pairs == *other
    }
}
#[cfg(test)]
fn assert_pairs(p: &Pcm, want: &[f32]) {
    assert_eq!(p.len(), want.len());
    for (i, &v) in want.iter().enumerate() {
        // Stereo parts count twice here to tell them apart.
        match p.full(i).unwrap_or(front(p[i])) {
            [l, .., 0.] => assert_eq!((l * 2., p[i][0] * 2.), (v, v)),
            [.., s] => assert_eq!((s, p[i][0] * 2.), (v, v)),
        }
    }
}

#[test]
fn channels_stay_with_their_pairs() {
    let all = |v: f32| -> Mixed { std::array::from_fn(|i| if i < 2 { v / 2. } else { v }) };
    let mut p = Pcm::default();
    p.extend_from_slice(&[[1.; 2], [2.; 2]]);
    assert!(!p.wide());
    p.add(true, [all(6.), all(8.)]);
    p.push([5.; 2]);
    assert_pairs(&p, &[2., 4., 6., 8., 10.]);
    assert!(p.wide() && p.full(4).is_none());
    p.add(true, [all(12.)]);
    p.remove_front(1);
    assert_pairs(&p, &[4., 6., 8., 10., 12.]);
    assert_pairs(&p.part(1..4).unwrap(), &[6., 8., 10.]);
    assert!(p.part(3..6).is_none());
    p.delay(2);
    p.truncate(5);
    p.resize(6);
    assert_pairs(&p, &[0., 0., 4., 6., 8., 0.]);
    let mut q = Pcm::from(vec![[3.; 2]]);
    q.append(&mut p.part(2..4).unwrap());
    assert_pairs(&q, &[6., 4., 6.]);
    q.remove_front(3);
    assert!(q.is_empty() && !q.wide());
    q.add(false, [all(1.)]);
    assert!(q.len() == 1 && !q.wide());
}

#[test]
fn stereo_between_surround_chunks_keeps_front_left_and_right() {
    let mut pcm = Pcm::default();
    pcm.push_full([1., -1.], [0.5; SPEAKERS]);
    pcm.push([0.2, -0.3]);
    let mut tail = Pcm::default();
    tail.push_full([0., 0.], [0.75; SPEAKERS]);
    pcm.append(&mut tail);
    assert_eq!(pcm.full(1), Some(front([0.2, -0.3])));
    assert_eq!(pcm.full(2), Some([0.75; SPEAKERS]));
    assert_eq!(
        pcm.part(1..3).unwrap().into_pairs(),
        [[0.2, -0.3], [0., 0.]]
    );
    assert!(tail.is_empty() && !tail.wide());
}
