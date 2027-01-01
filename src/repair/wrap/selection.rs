//! Prefer a usable original header, then a matching nearby file, then inferred settings.
use super::{
    headers::{Front, front, healthy},
    input::Joint,
    invent::invent,
    pictures,
};
use crate::{
    index,
    repair::{Job, near, scan::Shape},
};
use std::{ops::Range, path::Path};

pub(super) struct Search<'a> {
    shape: Shape,
    list: &'a [Range<u64>],
    best: (usize, f64),
    chosen: Option<(Front, String)>,
    partial: Vec<Front>,
}

impl<'a> Search<'a> {
    pub(super) fn new(shape: Shape, list: &'a [Range<u64>]) -> Self {
        Self {
            shape,
            list: &list[..list.len().min(3)],
            best: (0, 0.),
            chosen: None,
            partial: vec![],
        }
    }
    pub(super) fn valid(&self, job: &Job, front: Front) -> Option<(Front, String)> {
        (self.rate(job, &front, false).0 > 0).then_some((front, String::new()))
    }
    fn rate(&self, job: &Job, front: &Front, neighbor: bool) -> (usize, f64) {
        let mut sum = (0, 0.);
        for r in self.list {
            let Some(s) = job.stretch(r, front, self.shape) else {
                continue;
            };
            let length = pictures::duration(&s, front, !neighbor);
            if length > 0. {
                sum = (sum.0 + 1, sum.1 + length);
            }
        }
        sum
    }
    fn enough(&self) -> bool {
        self.best.0 > 0 && self.best.0 + self.list.len() / 3 >= self.list.len()
    }
    fn consider(&mut self, job: &Job, f: Front, neighbor: Option<&Path>, inferred: bool) {
        let score = self.rate(job, &f, neighbor.is_some());
        if score.1 <= self.best.1 {
            return;
        }
        let origin = if let Some(path) = neighbor {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("using the settings of {name}")
        } else if inferred {
            "with settings derived from its contents".into()
        } else {
            String::new()
        };
        self.best = score;
        self.chosen = Some((f, origin));
    }
    fn originals(&mut self, job: &mut Job) -> Option<()> {
        for &(shape, pos) in &job.map.heads {
            if shape != self.shape {
                continue;
            }
            index::active()?;
            if let Some(f) = front(&mut job.input, shape, pos) {
                if f.partial {
                    self.partial.push(f);
                } else {
                    self.consider(job, f, None, false);
                }
            }
        }
        Some(())
    }
    pub(super) fn select(&mut self, job: &mut Job, kinds: &[&str]) -> Option<(Front, String)> {
        self.originals(job)?;
        if self.enough() {
            return self.chosen.take();
        }
        (job.report)("Looking for settings that fit…".into());
        for path in near::list(job.path, kinds) {
            index::active()?;
            if let Some(f) = healthy(&path, self.shape) {
                self.consider(job, f, Some(&path), false);
                if self.enough() {
                    return self.chosen.take();
                }
            }
        }
        for r in self.list {
            index::active()?;
            let mut input = Joint::open(job.path, &[], r.clone())?;
            if let Some(f) = invent(&mut input, self.shape, &self.partial, job) {
                self.consider(job, f, None, true);
                if self.enough() {
                    break;
                }
            }
        }
        self.chosen.take()
    }
}
