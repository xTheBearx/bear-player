// Compare interpretations over the same pictures. A cleaner picture is
// only a preference, never proof that the other bit depth is impossible.
use super::*;
use crate::hevc::probe::Plan;

#[derive(Default)]
struct Trial {
    valid: usize,
    shown: usize,
    edges: f64,
}

fn trial(plan: &Plan, pictures: &[Vec<u8>]) -> Option<Trial> {
    let video = guess::Video {
        codec: Codec::Hevc,
        sets: plan.sets(),
        fps: None,
        origin: String::new(),
        inferred: None,
    };
    let mut viewer = clips::Viewer::new(&video.track()?)?;
    let mut trial = Trial::default();
    for picture in pictures {
        index::active()?;
        if viewer.intact(picture) {
            trial.valid += 1;
            let (edges, shown) = viewer.rough();
            trial.edges += edges;
            trial.shown += shown;
        }
    }
    Some(trial)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Preference {
    Only(usize),
    Cleaner(usize),
    Tie,
    Insufficient,
}

fn compare(a: &Trial, b: &Trial, count: usize) -> Preference {
    let fits = |trial: &Trial| trial.valid * 4 >= count * 3 && count > 0;
    match (fits(a), fits(b)) {
        (true, false) if b.valid * 4 <= count => return Preference::Only(8),
        (false, true) if a.valid * 4 <= count => return Preference::Only(10),
        (true, true) => (),
        _ => return Preference::Insufficient,
    }
    if a.shown < 4 || a.shown != b.shown || a.valid != b.valid {
        return Preference::Tie;
    }
    let x = a.edges / a.shown as f64;
    let y = b.edges / b.shown as f64;
    // Small differences can be rounding or deliberate edges in the scene.
    let margin = 0.02_f64.max(0.1 * x.abs().max(y.abs()));
    if (x - y).abs() <= margin {
        return Preference::Tie;
    }
    Preference::Cleaner(if x < y { 8 } else { 10 })
}

pub(super) fn assess(sample: &Sample, plans: &[Plan; 2]) -> Option<Preference> {
    let area = plans[0].size.iter().copied().product::<usize>();
    let limit = (24_000_000 / area.max(1)).clamp(8, 16);
    let pictures = sample.pictures(&Codec::Hevc, limit);
    let a = trial(&plans[0], &pictures)?;
    let b = trial(&plans[1], &pictures)?;
    Some(compare(&a, &b, pictures.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(valid: usize, edges: f64) -> Trial {
        Trial {
            valid,
            shown: valid,
            edges,
        }
    }

    #[test]
    fn only_substantial_evidence_changes_the_preference() {
        let a = score(8, 4.);
        let b = score(8, 2.);
        assert_eq!(compare(&a, &b, 8), Preference::Cleaner(10));
        assert_eq!(compare(&b, &a, 8), Preference::Cleaner(8));
        assert_eq!(compare(&a, &score(8, 4.1), 8), Preference::Tie);
        assert_eq!(compare(&a, &score(2, 0.), 8), Preference::Only(8));
        assert_eq!(compare(&score(0, 0.), &b, 8), Preference::Only(10));
        assert_eq!(compare(&a, &score(7, 0.), 8), Preference::Tie);
        let missing = score(0, 0.);
        assert_eq!(compare(&missing, &missing, 0), Preference::Insufficient);
        assert_eq!(compare(&a, &score(5, 0.), 8), Preference::Insufficient);
    }
}
