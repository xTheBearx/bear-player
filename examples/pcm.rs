// Write decoded PCM to standard output for sample comparisons.
use std::io::{Write, stdout};
fn main() {
    let m = bear_player::Media::open(std::path::Path::new(&std::env::args().nth(1).unwrap()));
    #[cfg(feature = "wma-trace")]
    if std::env::args().nth(2).as_deref() == Some("--wma-modes") {
        eprintln!(
            "WMA_MODES {}",
            serde_json::json!(bear_player::wma_trace::take())
        );
    }
    let m = m.unwrap();
    let mut w = stdout().lock();
    for s in m.samples.into_iter().flatten() {
        w.write_all(&s.to_le_bytes()).unwrap()
    }
}
