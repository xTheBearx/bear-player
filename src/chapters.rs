// Read chapter markers and names from media containers.
use crate::containers::{atom, element, elements};
pub(crate) fn mp4(b: &[u8]) -> Option<Vec<(f64, String)>> {
    let data = atom(atom(b, b"udta")?, b"chpl")?;
    let mut s = data.get(if *data.first()? == 1 { 8 } else { 4 }..)?;
    let count = *s.first()?;
    s = &s[1..];
    let mut out = vec![];
    for _ in 0..count {
        let start = u64::from_be_bytes(s.get(..8)?.try_into().ok()?) as f64 / 1e7;
        let n = *s.get(8)? as usize;
        out.push((
            start,
            String::from_utf8_lossy(s.get(9..9 + n)?).into_owned(),
        ));
        s = &s[9 + n..];
    }
    Some(out)
}
pub(crate) fn mkv(b: &[u8]) -> Option<Vec<(f64, String)>> {
    let edition = element(b, 0x45b9)?;
    let mut out = vec![];
    for (_, entry) in elements(edition).filter(|v| v.0 == 0xb6).take(4096) {
        let raw = element(entry, 0x91)?;
        if raw.len() > 8 {
            return None;
        }
        let start = raw.iter().fold(0u64, |v, &b| v * 256 + b as u64) as f64 / 1e9;
        let title = element(entry, 0x80)
            .and_then(|v| element(v, 0x85))
            .unwrap_or_default();
        out.push((
            start,
            String::from_utf8_lossy(&title[..title.len().min(1024)]).into_owned(),
        ));
    }
    Some(out)
}
/// Parse up to 4,096 lines of timestamp and title in input order.
/// Colon-separated time fields are accumulated in base 60. Invalid lines are
/// skipped and start times are returned in seconds.
///
/// ```
/// let chapters = bear_player::chapters::sidecar("01:30.5 Intro");
/// assert_eq!(chapters, [(90.5, String::from("Intro"))]);
/// ```
pub fn sidecar(s: &str) -> Vec<(f64, String)> {
    s.lines()
        .filter_map(|line| {
            let (stamp, title) = line.trim().split_once(char::is_whitespace)?;
            let t = stamp
                .split(':')
                .try_fold(0., |t, v| Some(t * 60. + v.parse::<f64>().ok()?))?;
            (t.is_finite() && t >= 0.).then(|| (t, title.trim().to_string()))
        })
        .take(4096)
        .collect()
}
#[test]
fn parse_text() {
    assert_eq!(
        sidecar("00:01:30.25 Intro\ninvalid\n100 Next"),
        [(90.25, "Intro".into()), (100., "Next".into())]
    )
}
