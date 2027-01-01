//! Consolidated integration tests for `deadband`.

#![cfg(test)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]
#![expect(
    clippy::disallowed_types,
    reason = "integration tests hold child daemon processes to stop them when each test ends"
)]

mod integration {
    mod completion;
    #[cfg(feature = "tui")]
    mod conventions;
    mod declarations;
    mod dispatch;
    mod label;
    mod run;
    mod skills;
    mod usage;
}
