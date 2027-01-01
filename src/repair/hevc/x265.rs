// Recover x265 settings from surviving notes or verified key pictures.
use super::{Bench, Plan, ROOM, SIZES, Sample, Search, Unit};
use super::{MIN_ORDER, index, measure, order, refine};

#[cfg(test)]
mod tests;

/// What x265 writes about itself: words that stand alone or have a value.
struct Told(Vec<String>);
impl Told {
    fn new(notes: &[String]) -> Option<Self> {
        let list = notes.iter().filter(|n| n.starts_with("x265"));
        let text = list.max_by_key(|n| n.len())?;
        Some(Self(text.split(' ').map(str::to_owned).collect()))
    }
    fn on(&self, key: &str) -> bool {
        self.0.iter().any(|w| w == key)
    }
    fn text(&self, key: &str) -> Option<&str> {
        let mut words = self.0.iter().filter_map(|w| w.split_once('='));
        words.find(|w| w.0 == key).map(|w| w.1)
    }
    fn number(&self, key: &str) -> Option<usize> {
        self.text(key)?.parse().ok()
    }
    /// Coded dimensions, visible crop and coding block sizes.
    fn geometry(&self) -> Option<Plan> {
        let (w, h) = self.text("input-res")?.split_once('x')?;
        let size: [usize; 2] = [w.parse().ok()?, h.parse().ok()?];
        let log = |key| {
            self.number(key)
                .filter(|v| v.is_power_of_two())
                .map(|v| v.ilog2() as usize)
        };
        let min = log("min-cu-size")?.clamp(3, 6);
        let ctb = log("ctu")?.clamp(4, 6).max(min);
        let coded = size.map(|v| v.next_multiple_of(1 << min));
        let split = |key| Some(self.number(key)?.clamp(1, 4) - 1);
        Some(Plan {
            size: coded,
            crop: [coded[0] - size[0], coded[1] - size[1]],
            depth: self.number("bitdepth")?.clamp(8, 12),
            ctb,
            min,
            transform: log("max-tu-size")?.clamp(2, 5).min(ctb),
            split: [split("tu-inter-depth")?, split("tu-intra-depth")?],
            qdepth: log("qg-size").map(|v| ctb.saturating_sub(v)),
            ..Plan::default()
        })
    }

    fn plan(&self) -> Option<Plan> {
        let signed = |key| self.text(key)?.parse::<i32>().ok();
        let chroma = [signed("cbqpoffs"), signed("crqpoffs")];
        let strength = self.text("deblock").and_then(|v| {
            // Transform coefficients first, unlike in the parameter sets.
            let (tc, beta) = v.split_once(':')?;
            Some([beta.parse().ok()?, tc.parse().ok()?])
        });
        Some(Plan {
            amp: self.on("amp"),
            sao: self.on("sao"),
            temporal: self.on("temporal-mvp"),
            strong: self.on("strong-intra-smoothing"),
            constrained: self.on("constrained-intra"),
            skip: self.on("tskip"),
            hiding: self.on("signhide"),
            chroma: chroma.map(|v| v.unwrap_or(0).clamp(-12, 12)),
            weight: [self.on("weightp"), self.on("weightb")],
            sync: self.on("wpp"),
            deblock: strength
                .filter(|_| !self.on("no-deblock"))
                .or((!self.on("no-deblock")).then_some([0; 2])),
            ..self.geometry()?
        })
    }
}

pub(super) fn from_notes(
    sample: &Sample,
    units: &[Unit],
    base: &Plan,
    notes: &[String],
) -> Option<Plan> {
    let told = Told::new(notes)?;
    let plan = Plan {
        ids: base.ids.clone(),
        poc_bits: told.number("log2-max-poc-lsb").unwrap_or(8).clamp(4, 16),
        refs: [1; 2],
        ..told.plan()?
    };
    refine(sample, units, plan, true)
}

// Ultrafast uses these options together. Scoring each option separately
// pushes even common frame sizes outside the general search budget.
fn profile(base: &Plan, size: [usize; 2], sync: bool, depth: usize) -> Plan {
    let coded = size.map(|v| v.next_multiple_of(16));
    Plan {
        size: coded,
        crop: [coded[0] - size[0], coded[1] - size[1]],
        ctb: 5,
        min: 4,
        sao: false,
        hiding: false,
        qdepth: Some(0),
        sync,
        depth,
        ..base.clone()
    }
}

fn checked(bench: &mut Bench, units: &[Unit], mut plan: Plan) -> Option<Plan> {
    let parsed = plan.parsed()?;
    let rows = plan.size[1].div_ceil(1 << plan.ctb);
    let exact = |key: &Unit| {
        let head = key.header(&parsed, 0)?;
        if !head.fine || head.first_tree_block() != 0 || head.lists() != 2 {
            return None;
        }
        if head.rows() != 0 && head.rows() != rows {
            return None;
        }
        let result = bench.run(key, &head, &parsed);
        (result.exact && result.done == result.all).then_some(())
    };
    keys(units).find_map(exact)?;
    // Old disk fragments may decode perfectly but repeat or jump in time.
    if units.iter().any(|u| !u.key()) && order(units, &parsed) <= MIN_ORDER {
        return None;
    }
    let (luma, width) = bench.plane(0);
    // A coded height of 368 may represent 360 visible lines or all 368.
    if !measure::padded(luma, width, plan.crop) {
        plan.crop = [0; 2];
    }
    Some(plan)
}

// A recording with gaps may start with an incomplete key picture.
fn keys(units: &[Unit]) -> impl Iterator<Item = &Unit> {
    units
        .iter()
        .filter(|u| u.leads && u.key() && u.len() >= 300)
        .take(2)
}

// Wavefront coding depends on the encoder's thread pool. Without
// SAO both depths can fit the same slice, so prefer 8 when tied.
pub(super) fn ultrafast(
    sample: &Sample,
    units: &[Unit],
    base: &Plan,
    search: &Search,
) -> Option<Plan> {
    if search.deep || search.late() {
        return None;
    }
    keys(units).next()?;
    let mut bench = Bench::new(ROOM);
    for size in SIZES {
        for (sync, depth) in [(false, 8), (true, 8), (false, 10), (true, 10)] {
            index::active()?;
            if search.late() {
                return None;
            }
            let plan = profile(base, size, sync, depth);
            if let Some(plan) = checked(&mut bench, units, plan)
                && let Some(p) = refine(sample, units, plan, true)
            {
                return Some(p);
            }
        }
    }
    None
}
