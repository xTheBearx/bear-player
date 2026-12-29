// Parameter sets in use. They stay in raw form until a slice needs them,
// because a picture set can only be read together with its sequence.
use super::{
    params::{Pps, Sps, owner},
    read::{Reader, unescape},
};
use std::{collections::BTreeMap, sync::Arc};

pub type Pair = (Arc<Sps>, Arc<Pps>);
#[derive(Default, Clone)]
pub struct Sets {
    seqs: BTreeMap<usize, (Vec<u8>, Arc<Sps>)>,
    raw: BTreeMap<usize, (usize, Vec<u8>)>,
    parsed: BTreeMap<usize, Pair>,
}
impl Sets {
    /// Whether this unit would change a stored set.
    pub fn changes(&self, nal: &[u8]) -> bool {
        let mut data = vec![];
        unescape(nal, &mut data);
        let mut r = Reader::new(&data);
        r.get(8);
        if nal[0] & 31 == 8 {
            let Some((id, _)) = owner(&mut r) else {
                return false;
            };
            return self.raw.get(&id).is_none_or(|s| s.1 != data);
        }
        r.get(24);
        let id = r.ue() as usize;
        self.seqs.get(&id).is_none_or(|s| s.0 != data)
    }
    /// Store a sequence or picture parameter set.
    pub fn add(&mut self, nal: &[u8]) -> Option<()> {
        let mut data = vec![];
        unescape(nal, &mut data);
        let mut r = Reader::new(&data);
        let head = r.get(8);
        if head & 31 == 8 {
            let (id, seq) = owner(&mut r)?;
            if self.raw.get(&id).is_none_or(|s| s.1 != data) {
                self.parsed.remove(&id);
                self.raw.insert(id, (seq, data));
            }
            return Some(());
        }
        let (id, sps) = Sps::parse(&mut r)?;
        if self.seqs.get(&id).is_none_or(|s| s.0 != data) {
            let raw = &self.raw;
            self.parsed
                .retain(|k, _| raw.get(k).is_none_or(|s| s.0 != id));
            self.seqs.insert(id, (data, Arc::new(sps)));
        }
        Some(())
    }
    /// Picture size and rate of any sequence.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        let s = &self.seqs.values().next()?.1;
        let (w, h) = s.size();
        Some(([w, h], s.fps))
    }
    /// Sets that were in use before.
    pub fn known(&self, id: usize) -> Option<Pair> {
        self.parsed.get(&id).cloned()
    }
    pub fn get(&mut self, id: usize) -> Option<Pair> {
        if let Some(p) = self.parsed.get(&id) {
            return Some(p.clone());
        }
        let (seq, data) = self.raw.get(&id)?;
        let sps = self.seqs.get(seq)?.1.clone();
        let mut r = Reader::new(data);
        r.get(8);
        let pps = Arc::new(Pps::parse(&mut r, &sps)?);
        self.parsed.insert(id, (sps.clone(), pps.clone()));
        Some((sps, pps))
    }
}
