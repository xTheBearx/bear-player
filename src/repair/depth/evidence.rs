// Resolve depth using key-frame evidence, surviving headers and trial decodes.
use super::quality::Preference;
use super::*;
use crate::hevc::{evidence, probe::Plan};

type Hint = (usize, &'static str);

fn unique(mut values: impl Iterator<Item = usize>) -> Option<usize> {
    let first = values.next()?;
    values.all(|n| n == first).then_some(first)
}

fn config(b: &[u8]) -> Option<usize> {
    // Read only the fixed part of hvcC. Arrays can be lost with the index.
    let b = b.get(..23)?;
    if b[0] != 1 || b[13] & 0xf0 != 0xf0 || b[15] & 0xfc != 0xfc {
        return None;
    }
    if b[16] & 0xfc != 0xfc || b[17] != b[18] || b[21] & 3 != 3 {
        return None;
    }
    match b[17] {
        0xf8 => Some(8),
        0xfa => Some(10),
        _ => None,
    }
}

fn note(text: &str, size: [usize; 2]) -> Option<usize> {
    let words = text.strip_prefix("x265 (build ")?.split_ascii_whitespace();
    let mut value = None;
    for field in words {
        if let Some(res) = field.strip_prefix("input-res=") {
            let (w, h) = res.split_once('x')?;
            let given: [usize; 2] = [w.parse().ok()?, h.parse().ok()?];
            if given != size {
                return None;
            }
        }
        if let Some(bits) = field.strip_prefix("bitdepth=") {
            value = Some(bits.parse().ok()?);
        }
    }
    value.filter(|n| matches!(n, 8 | 10))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Origin {
    Sps,
    Detached,
    Notes,
}
type Metadata = Option<(usize, Origin)>;
fn metadata(sample: &Sample, map: &Map, plan: &Plan) -> Metadata {
    let [w, h] = plan.size;
    let size = [w - plan.crop[0], h - plan.crop[1]];
    let matching = sample.sets.iter().filter_map(|s| {
        let (coded, bits) = hevc::details(s)?;
        (coded == plan.size).then_some(bits)
    });
    if let Some(n @ (8 | 10)) = unique(matching) {
        return Some((n, Origin::Sps));
    }
    let words = sample.notes.iter().chain(&map.notes);
    let notes = words.filter_map(|s| note(s, size));
    let headers = map.records.iter().filter(|r| r.0 == Codec::Hevc);
    let mut configs = headers.filter_map(|r| config(&r.1)).peekable();
    let why = if configs.peek().is_some() {
        Origin::Detached
    } else {
        Origin::Notes
    };
    Some((unique(notes.chain(configs))?, why))
}

fn digest(sample: &Sample, plans: &[Plan; 2]) -> Option<Hint> {
    let results = sample.checks.iter().filter_map(|(i, suffix)| {
        index::active()?;
        let key = &sample.units.get(*i)?.data;
        let check = |p| evidence::verify(p, key, suffix);
        match (check(&plans[0]), check(&plans[1])) {
            (Some(true), Some(false) | None) => Some(8),
            (Some(false) | None, Some(true)) => Some(10),
            _ => None,
        }
    });
    Some((unique(results)?, "verified picture hash"))
}

fn describe(plan: &Plan, s: &Sample, map: &Map) -> Vec<Vec<u8>> {
    let mut sets = plan.sets();
    hdr::enrich(&mut sets, s, map);
    sets
}

fn plans(plan: &Plan) -> [Plan; 2] {
    [8, 10].map(|depth| Plan {
        depth,
        ..plan.clone()
    })
}

impl State {
    /// A detached header can be a fragment of another recording. Compare
    /// pictures before consulting it, even if the header appears complete.
    pub(in crate::repair) fn rebuild(&self, samples: &[Sample]) -> bool {
        self.mode.forced()
            || self.mode == RepairDepth::Both
            || samples.iter().any(|s| !s.checks.is_empty())
    }

    pub(in crate::repair) fn local(&self, ss: &[Sample], map: &Map) -> bool {
        let hint = |s: &Sample| {
            let has_notes = s.notes.iter().any(|n| n.starts_with("x265"));
            has_notes || !s.checks.is_empty() || !s.sets.is_empty()
        };
        !self.automatic()
            || map.notes.iter().any(|n| n.starts_with("x265"))
            || map.records.iter().any(|r| r.0 == Codec::Hevc)
            || ss.iter().any(hint)
    }

    pub(in crate::repair) fn select(
        &mut self,
        mut plan: Plan,
        sample: &Sample,
        map: &Map,
    ) -> Result<Vec<Vec<u8>>, String> {
        hdr::apply(&mut plan, sample, map);
        if !matches!(plan.depth, 8 | 10) {
            return Ok(describe(&plan, sample, map));
        }
        let options = plans(&plan);
        let (bits, why) = self.choose(sample, map, &options, &plan)?;
        index::active().ok_or(STOP)?;
        let sets = describe(&options[usize::from(bits == 10)], sample, map);
        if self.mode == RepairDepth::Both && self.comparable {
            let other = &options[usize::from(bits == 8)];
            let data = describe(other, sample, map);
            let record = boxes::hevc(&data, other.depth);
            self.other = Some((other.depth, record.ok_or(NOTHING)?));
        }
        self.detail = format!("{bits}-bit HEVC ({why})");
        Ok(sets)
    }

    fn choose(
        &mut self,
        sample: &Sample,
        map: &Map,
        options: &[Plan; 2],
        plan: &Plan,
    ) -> Result<Hint, String> {
        if let Some(hit) = digest(sample, options) {
            self.proven = true;
            return Ok(hit);
        }
        index::active().ok_or(STOP)?;
        let hint = metadata(sample, map, plan);
        if !self.mode.forced() && sample.checks.is_empty() {
            match hint {
                Some((n, Origin::Sps)) => return Ok((n, "sequence header")),
                Some((n, Origin::Notes)) => return Ok((n, "encoder notes")),
                _ => (),
            }
        }
        let score = quality::assess(sample, options);
        let score = score.unwrap_or(Preference::Insufficient);
        if let Preference::Only(bits) = score {
            return Ok((bits, "only matching depth"));
        }
        self.guess(score, hint.map(|h| h.0), plan.depth)
    }

    fn guess(
        &mut self,
        score: Preference,
        hint: Option<usize>,
        default: usize,
    ) -> Result<Hint, String> {
        if let Some(n) = self.mode.requested() {
            if n == 12 {
                return self.reject("Unverified 12-bit settings".into());
            }
            self.manual = true;
            return Ok(if self.mode.forced() {
                (n, "manual override")
            } else {
                (n, "manual choice")
            });
        }
        self.uncertain = true;
        self.comparable = score != Preference::Insufficient;
        if !self.comparable {
            return Ok((default, "uncertain, too few intact pictures"));
        }
        if let Some(n) = hint {
            return Ok((n, "unverified metadata, uncertain"));
        }
        Ok(match score {
            Preference::Cleaner(n) => (n, "fewer block artifacts, uncertain"),
            _ => (default, "bit depth uncertain"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ten() -> Plan {
        Plan {
            depth: 10,
            ..Plan::default()
        }
    }

    #[test]
    fn a_short_sps_must_describe_the_same_picture_size() {
        let mut unit = ten().sets().remove(1);
        unit.truncate(unit.len() - 2);
        let sample = Sample {
            sets: vec![unit],
            ..Sample::default()
        };
        let map = Map::default();
        let mut plan = Plan::default();
        let hint = metadata(&sample, &map, &plan);
        assert_eq!(hint, Some((10, Origin::Sps)));
        plan.size = [640, 360];
        assert_eq!(metadata(&sample, &map, &plan), None);
    }

    #[test]
    fn reject_incomplete_or_contradictory_configuration_fields() {
        let mut record = boxes::hevc(&ten().sets(), 10).unwrap();
        assert_eq!(config(&record[..23]), Some(10));
        for n in 0..23 {
            assert_eq!(config(&record[..n]), None);
        }
        record[18] = 248;
        assert_eq!(config(&record), None);
        record[17] = 248;
        assert_eq!(config(&record), Some(8));
        record[13] = 0;
        assert_eq!(config(&record), None);
    }

    #[test]
    fn disregard_other_sizes_and_conflicting_fragments() {
        let record = boxes::hevc(&ten().sets(), 10).unwrap();
        let sample = Sample::default();
        let plan = Plan::default();
        let mut map = Map::default();
        let note = "x265 (build 1) bitdepth=8";
        map.notes.push(format!("{note} input-res=320x180"));
        assert_eq!(metadata(&sample, &map, &plan), None);
        map.records.push((Codec::Hevc, record));
        let hint = metadata(&sample, &map, &plan);
        assert_eq!(hint, Some((10, Origin::Detached)));
        map.notes.push(format!("{note} input-res=1920x1080"));
        assert_eq!(metadata(&sample, &map, &plan), None);
    }

    #[test]
    fn insufficient_evidence_is_uncertain_without_an_alternate() {
        let mut s = State::new(RepairDepth::Both);
        s.guess(Preference::Insufficient, None, 8).unwrap();
        s.confirm_bits(8).unwrap();
        let result = s.result("test.mp4".into(), String::new());
        assert!(result.uncertain);
        assert!(!result.can_compare);
        assert_eq!(result.confidence, RepairConfidence::Uncertain);
    }

    #[test]
    fn keep_the_choice_but_clear_alternates_between_attempts() {
        let mut state = State::new(RepairDepth::Both);
        state.other = Some((10, vec![2]));
        state.uncertain = true;
        state.confirm_bits(8).unwrap();
        state.reset();
        assert!(!state.uncertain);
        assert_eq!(state.mode, RepairDepth::Both);
        assert_eq!(state.other, None);
        assert_eq!(state.selected, None);
    }
}
