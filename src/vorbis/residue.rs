//! Classify partitions and distribute residue vectors to spectral channels.
use super::{Book, Input, Residue};

pub(super) struct Spectrum<'a> {
    pub(super) out: &'a mut [Vec<f64>],
    pub(super) ids: &'a [usize],
    pub(super) used: &'a [bool],
}
impl Spectrum<'_> {
    fn channels(&self, joined: bool) -> Vec<usize> {
        if joined {
            vec![0]
        } else {
            self.ids.iter().copied().filter(|&i| self.used[i]).collect()
        }
    }
}
struct Stage<'a> {
    books: &'a [Book],
    active: &'a [usize],
    cats: &'a [Vec<usize>],
    pass: usize,
}
impl Residue {
    fn decode(&self, b: &mut Input, into: &mut Spectrum, stage: &Stage, i: usize) -> Option<()> {
        let base = self.begin + self.size * i;
        for (r, &ch) in stage.active.iter().enumerate() {
            if let Some(k) = self.passes[stage.cats[r][i]][stage.pass] {
                self.partition(b, stage.books.get(k)?, into, (base, ch))?;
            }
        }
        Some(())
    }

    pub(super) fn read(b: &mut Input) -> Option<Self> {
        let kind = b.get(16)?;
        if kind > 2 {
            return None;
        }
        let begin = b.get(24)?;
        let end = b.get(24)?;
        let size = b.get(24)? + 1;
        let classes = b.get(6)? + 1;
        let class = b.get(8)?;
        let passes = Self::passes(b, classes)?;
        Some(Self {
            kind,
            begin,
            end,
            size,
            class,
            passes,
        })
    }
    fn passes(b: &mut Input, classes: usize) -> Option<Vec<[Option<usize>; 8]>> {
        let mut flags = vec![];
        for _ in 0..classes {
            let low = b.get(3)?;
            flags.push(low | if b.bit()? { b.get(5)? << 3 } else { 0 })
        }
        let mut passes = vec![];
        for f in flags {
            let mut row = [None; 8];
            for (j, cell) in row.iter_mut().enumerate() {
                if f & (1 << j) != 0 {
                    *cell = Some(b.get(8)?)
                }
            }
            passes.push(row)
        }
        Some(passes)
    }

    fn classify(
        &self,
        b: &mut Input,
        phrase: &Book,
        group: usize,
        cats: &mut [Vec<usize>],
    ) -> Option<()> {
        for row in cats {
            let mut v = phrase.symbol(b)?;
            for j in (0..phrase.dim).rev() {
                if group + j < row.len() {
                    row[group + j] = v % self.passes.len()
                }
                v /= self.passes.len();
            }
        }
        Some(())
    }
    fn partition(
        &self,
        b: &mut Input,
        book: &Book,
        into: &mut Spectrum,
        (base, ch): (usize, usize),
    ) -> Option<()> {
        let ids = into.ids;
        let out = &mut into.out;
        let steps = self.size / book.dim;
        if steps * book.dim != self.size {
            return None;
        }
        for j in 0..steps {
            for (t, &v) in book.vector(b)?.iter().enumerate() {
                let index = base
                    + if self.kind == 0 {
                        t * steps + j
                    } else {
                        j * book.dim + t
                    };
                if self.kind == 2 {
                    out[ids[index % ids.len()]][index / ids.len()] += v
                } else {
                    out[ch][index] += v
                }
            }
        }
        Some(())
    }
    pub(super) fn add(&self, b: &mut Input, books: &[Book], mut into: Spectrum) -> Option<()> {
        let (ids, used) = (into.ids, into.used);
        if !ids.iter().any(|&i| used[i]) {
            return Some(());
        }
        let joined = self.kind == 2;
        let active = into.channels(joined);
        let n = into.out[0].len() * if joined { ids.len() } else { 1 };
        let parts = self.end.min(n).saturating_sub(self.begin) / self.size;
        let phrase = books.get(self.class)?;
        let mut cats = vec![vec![0; parts]; active.len()];
        for pass in 0..8 {
            for group in (0..parts).step_by(phrase.dim) {
                if pass == 0 {
                    self.classify(b, phrase, group, &mut cats)?;
                }
                let end = parts.min(group + phrase.dim);
                let stage = Stage {
                    books,
                    active: &active,
                    cats: &cats,
                    pass,
                };
                for i in group..end {
                    self.decode(b, &mut into, &stage, i)?;
                }
            }
        }
        Some(())
    }
}
