//! Starts deadband's threads. The operating system can refuse a new thread,
//! for example when the user has reached the limit on threads or processes.
//! [`thread`] hands that refusal back as an error, so a caller decides what
//! a missing thread means and no thread panics.

use std::io;
use std::thread::{Builder, JoinHandle};

/// Starts `run` on a new thread named `name`.
///
/// # Errors
///
/// Returns the operating system's error when it refuses the thread.
pub(crate) fn thread<T: Send + 'static>(
    name: &str,
    run: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    Builder::new().name(name.to_owned()).spawn(run)
}
