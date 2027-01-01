//! Release identity and common error type for update checks.
pub(super) const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub(super) const REPO: &str = "xTheBearx/bear-player";
pub(super) const BAD: &str = "Invalid release details";
pub(super) type Result<T> = std::result::Result<T, &'static str>;
