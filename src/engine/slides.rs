//! Keep still-image timing independent of the decoder and video speed.

/// Zero is the manual stop. Only timed stops have a deadline.
pub const SLIDE_SECONDS: [u8; 8] = [0, 1, 2, 3, 5, 10, 15, 30];

pub(super) fn label(interval: usize) -> String {
    match SLIDE_SECONDS[interval] {
        0 => "Manual".into(),
        1 => "1 second".into(),
        n => format!("{n} seconds"),
    }
}

/// Even a held image needs a finite, positive frame rate in the worker.
pub(super) fn seconds(interval: usize) -> f64 {
    SLIDE_SECONDS[interval].max(1) as f64
}

#[test]
fn manual_and_one_second_share_a_clock_but_have_different_deadlines() {
    assert_eq!(label(0), "Manual");
    assert_eq!(label(1), "1 second");
    assert_eq!(label(4), "5 seconds");
    assert_eq!(SLIDE_SECONDS[0], 0);
    assert_eq!(seconds(0), 1.);
    assert_eq!(seconds(1), 1.);
    assert_eq!(seconds(4), 5.);
}
