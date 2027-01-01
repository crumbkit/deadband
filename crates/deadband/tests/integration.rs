//! Consolidated integration tests for `deadband`.

#![cfg(test)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]
#![cfg_attr(
    feature = "cli",
    expect(
        clippy::disallowed_types,
        reason = "integration tests hold child daemon processes to stop them when each test ends"
    )
)]

mod integration {
    #[cfg(feature = "cli")]
    mod completion;
    #[cfg(feature = "tui")]
    mod conventions;
    mod declarations;
    #[cfg(feature = "cli")]
    mod dispatch;
    #[cfg(feature = "cli")]
    mod label;
    #[cfg(feature = "cli")]
    mod run;
    #[cfg(feature = "cli")]
    mod skills;
    #[cfg(feature = "cli")]
    mod usage;
}
