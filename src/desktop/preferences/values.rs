//! Direct values shared by typed, keyboard and pointer selections.
use super::*;

const ACCENTS: [&str; 7] = ["Blue", "Amber", "Mint", "Sky", "Violet", "Rose", "Lime"];
const CHANNELS: [u8; 5] = [0, 1, 2, 6, 8];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::desktop) enum Choice {
    Scheme,
    Size,
    Accent,
    Channels,
}

impl Choice {
    pub(in crate::desktop) fn labels(self) -> Vec<String> {
        match self {
            Self::Scheme => Look::ALL.map(|l| l.name().into()).into(),
            Self::Size => std::iter::once("Automatic".into())
                .chain(zoom::SIZES.map(|v| format!("{v} %")))
                .collect(),
            Self::Accent => ACCENTS.map(String::from).into(),
            Self::Channels => ["Automatic", "Mono", "Stereo", "5.1", "7.1"]
                .map(String::from)
                .into(),
        }
    }

    pub(in crate::desktop) fn index(self, d: &Draft) -> usize {
        match self {
            Self::Scheme => Look::ALL.iter().position(|l| *l == d.look).unwrap_or(0),
            Self::Size => zoom::SIZES
                .iter()
                .position(|v| Some(*v) == d.size)
                .map_or(0, |i| i + 1),
            Self::Accent => d.accent.map_or(0, |i| i + 1),
            Self::Channels => CHANNELS.iter().position(|v| *v == d.channels).unwrap_or(0),
        }
    }

    pub(super) fn choose(self, draft: &mut Draft, i: usize) {
        if i >= self.labels().len() {
            return;
        }
        match self {
            Self::Scheme => draft.look = Look::ALL[i],
            Self::Size => draft.size = i.checked_sub(1).map(|j| zoom::SIZES[j]),
            Self::Accent => draft.accent = i.checked_sub(1),
            Self::Channels => draft.channels = CHANNELS[i],
        }
    }
}

#[test]
fn preference_fields_round_trip_all_values_and_reject_invalid_entries() {
    use Choice::*;
    let mut d = Draft::default();
    for choice in [Scheme, Size, Accent, Channels] {
        for i in 0..choice.labels().len() {
            choice.choose(&mut d, i);
            choice.choose(&mut d, usize::MAX);
            assert_eq!(choice.index(&d), i);
        }
    }
    assert_eq!(Scheme.labels().len(), 4);
    assert_eq!(Channels.labels().len(), 5);
    assert_eq!(Size.labels()[3], "150 %");
}
