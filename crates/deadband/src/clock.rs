//! The owner of the clock (BASE-5). Every other module reads the monotonic
//! clock and the wall clock through these functions, and clippy.toml refuses
//! `Instant::now`, `SystemTime::now` and their `elapsed` methods elsewhere.

use std::time::{Duration, Instant, SystemTime};

/// Returns the monotonic clock's reading now.
#[must_use]
pub(crate) fn now() -> Instant {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/clock.rs owns the clock"
    )]
    Instant::now()
}

/// Returns the wall clock's reading now.
#[must_use]
pub(crate) fn wall() -> SystemTime {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/clock.rs owns the clock"
    )]
    SystemTime::now()
}

/// Returns the time that has passed since `earlier` on the monotonic clock,
/// or zero when `earlier` is later than now.
#[must_use]
pub(crate) fn since(earlier: Instant) -> Duration {
    now().saturating_duration_since(earlier)
}
