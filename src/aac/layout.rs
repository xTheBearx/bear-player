//! Resolve AAC channel arrangements and tagged program configurations.

use super::*;

const FC: Speaker = mix::FC;
const NO: Speaker = mix::NONE;
const FRONT: [Speaker; 2] = [mix::FL, mix::FR];
const SIDE: [Speaker; 2] = [mix::SL, mix::SR];
const BACK: [Speaker; 2] = [mix::BL, mix::BR];
const HIGH: [Speaker; 2] = [12, 14];
pub(super) type Element = (usize, [Speaker; 2]);
const CENTRE: Element = (SINGLE, [FC, NO]);
const SUB: Element = (LOW, [mix::LFE, NO]);
const SURROUND_22_2: &[Element] = &[
    CENTRE,
    (PAIR, [mix::FLC, mix::FRC]),
    (PAIR, FRONT),
    (PAIR, SIDE),
    (PAIR, BACK),
    (SINGLE, [mix::BC, NO]),
    SUB,
    SUB,
    (SINGLE, [13, NO]),
    (PAIR, HIGH),
    (PAIR, HIGH),
    (SINGLE, [11, NO]),
    (PAIR, [15, 17]),
    (SINGLE, [16, NO]),
    (SINGLE, [NO, NO]),
    (PAIR, [NO, NO]),
];
/// Elements of the predefined channel configurations. Configuration 7 has
/// wide front channels on paper, but encoders store the usual 7.1 in it.
pub(super) fn standard(config: usize) -> Option<&'static [Element]> {
    Some(match config {
        1 => &[CENTRE],
        2 => &[(PAIR, FRONT)],
        3 => &[CENTRE, (PAIR, FRONT)],
        4 => &[CENTRE, (PAIR, FRONT), (SINGLE, [mix::BC, NO])],
        5 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK)],
        6 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK), SUB],
        7 | 12 => &[CENTRE, (PAIR, FRONT), (PAIR, SIDE), (PAIR, BACK), SUB],
        _ => return extended(config),
    })
}
fn extended(config: usize) -> Option<&'static [Element]> {
    Some(match config {
        11 => &[
            CENTRE,
            (PAIR, FRONT),
            (PAIR, BACK),
            (SINGLE, [mix::BC, NO]),
            SUB,
        ],
        13 => SURROUND_22_2,
        14 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK), SUB, (PAIR, HIGH)],
        _ => return None,
    })
}
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Place {
    kind: usize,
    tag: Option<usize>,
    weights: [Gains; 2],
}
pub(super) fn places(elements: &[Element], tags: &[usize]) -> Vec<Place> {
    let count = |e: &Element| if e.0 == PAIR { 2 } else { 1 };
    let speakers: Vec<_> = elements
        .iter()
        .flat_map(|e| &e.1[..count(e)])
        .copied()
        .collect();
    let mut weights = mix::weights(&speakers).into_iter();
    elements
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut w = [Gains::default(); 2];
            for v in &mut w[..count(e)] {
                *v = weights.next().unwrap_or_default()
            }
            Place {
                kind: e.0,
                tag: tags.get(i).copied(),
                weights: w,
            }
        })
        .collect()
}
/// Program config element: an arbitrary list of tagged elements.
pub(super) fn program(r: &mut Bits) -> Option<Vec<Place>> {
    // Tag, profile and rate.
    r.skip(10)?;
    let mut counts = [0; 6];
    for (n, bits) in counts.iter_mut().zip([4, 4, 4, 2, 3, 4]) {
        *n = r.get(bits)?
    }
    for bits in [4, 4, 3] {
        if r.flag()? {
            r.skip(bits)?
        }
    }
    let (mut elements, mut tags) = (vec![], vec![]);
    for (row, &n) in counts[..3].iter().enumerate() {
        let (row_elements, row_tags) = row_layout(r, row, n)?;
        elements.extend(row_elements);
        tags.extend(row_tags);
    }
    for _ in 0..counts[3] {
        elements.push(SUB);
        tags.push(r.get(4)?);
    }
    r.skip(4 * counts[4] + 5 * counts[5])?;
    r.pos = r.pos.next_multiple_of(8);
    let n = r.get(8)?;
    r.skip(8 * n)?;
    (!elements.is_empty()).then(|| places(&elements, &tags))
}
fn row_layout(r: &mut Bits, row: usize, n: usize) -> Option<(Vec<Element>, Vec<usize>)> {
    let (mut elements, mut tags) = (vec![], vec![]);
    let mut list = vec![];
    for _ in 0..n {
        list.push((r.flag()? as usize, r.get(4)?))
    }
    let total: usize = list.iter().map(|e| e.0 + 1).sum();
    // An odd channel is the front or rear centre.
    let mut left = total;
    let mut side = 0;
    for (kind, tag) in list {
        let pair = [FRONT, SIDE, BACK][row];

        left -= kind + 1;
        let speakers = if kind == PAIR {
            pair
        } else if row == 0 && total % 2 == 1 && left == total - 1 {
            [FC, NO]
        } else if row == 2 && total % 2 == 1 && left == 0 {
            [mix::BC, NO]
        } else {
            side += 1;
            [pair[(side - 1) % 2], NO]
        };
        elements.push((kind, speakers));
        tags.push(tag);
    }

    Some((elements, tags))
}
/// Mixing gains of each element. Streams do not always hold the elements
/// which their configuration promises.
pub(super) fn arrange(places: &[Place], elements: &[Parsed]) -> Vec<[Gains; 2]> {
    let mut taken = vec![false; places.len()];
    let mut find = |e: &Parsed, exact: bool| {
        let i = places.iter().zip(&taken).position(|(p, &t)| {
            !t && p.kind == e.kind && (!exact || p.tag.is_none_or(|t| t == e.tag))
        })?;
        taken[i] = true;
        Some(places[i].weights)
    };
    let known: Option<Vec<_>> = elements
        .iter()
        .map(|e| find(e, true).or_else(|| find(e, false)))
        .collect();
    if let Some(v) = known {
        return v;
    }
    guess_layout(elements)
}
fn guess_layout(elements: &[Parsed]) -> Vec<[Gains; 2]> {
    let kinds = |p: &[Element]| {
        p.len() == elements.len() && p.iter().zip(elements).all(|(p, e)| p.0 == e.kind)
    };
    let guess = (1..=14).filter_map(standard).find(|p| kinds(p));
    let guess: Vec<Element> = match guess {
        Some(p) => p.to_vec(),
        // Two single channels are a stereo pair.
        None if elements.len() == 2 && elements.iter().all(|e| e.kind == SINGLE) => {
            vec![(SINGLE, [mix::FL, NO]), (SINGLE, [mix::FR, NO])]
        }
        None => elements
            .iter()
            .map(|e| (e.kind, [[FC, NO], FRONT, [NO, NO], SUB.1][e.kind]))
            .collect(),
    };
    self::places(&guess, &[])
        .into_iter()
        .map(|p| p.weights)
        .collect()
}
