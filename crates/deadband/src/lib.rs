//! deadband keeps a busy machine usable while many heavy jobs compete for it.

#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]

pub mod admission;
pub mod admit;
#[cfg(feature = "cli")]
pub mod cli;
pub mod client;
#[cfg(feature = "cli")]
pub mod daemon;
pub mod environment;
#[cfg(feature = "cli")]
mod file_id;
mod files;
#[cfg(feature = "cli")]
pub mod job;
#[cfg(feature = "cli")]
mod lock;
#[cfg(feature = "cli")]
pub mod name;
pub mod probe;
pub mod protocol;
#[cfg(feature = "cli")]
pub mod serve;
pub mod socket;
#[cfg(feature = "cli")]
mod spawn;
#[cfg(test)]
mod testing;
pub mod throttle;
#[cfg(feature = "tui")]
pub mod tui;

/// The name that deadband uses for itself.
pub const NAME: &str = "deadband";
