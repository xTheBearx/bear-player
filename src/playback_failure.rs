//! Keep retry policy independent of decoder and operating system wording.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Media(String),
    Stopped(String),
    Timeout,
    Cancelled,
}

impl Failure {
    pub(crate) fn restartable(&self, live: bool) -> bool {
        !live && matches!(self, Self::Stopped(_) | Self::Timeout)
    }
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self::Media(error)
    }
}

impl From<&str> for Failure {
    fn from(error: &str) -> Self {
        Self::Media(error.to_owned())
    }
}

impl From<Failure> for String {
    fn from(error: Failure) -> Self {
        error.to_string()
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Media(text) | Self::Stopped(text) => f.write_str(text),
            Self::Timeout => f.write_str("The decoder exceeded its time limit"),
            Self::Cancelled => f.write_str("Open cancelled"),
        }
    }
}

#[test]
fn only_transport_failures_restart_non_live_playback() {
    use Failure::*;
    let same = "Decoder stopped".to_string();
    assert!(!Media(same.clone()).restartable(false));
    assert!(!Cancelled.restartable(false));
    for error in [Stopped(same), Stopped("Un autre message".into()), Timeout] {
        assert!(error.restartable(false));
        assert!(!error.restartable(true));
    }
}
