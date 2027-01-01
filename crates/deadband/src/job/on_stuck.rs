//! Runs the `on_stuck` command of the daemon's config file. With the other
//! operations of the parent module, it is one of the operations of the module
//! that starts processes (PROC-1).
//!
//! The one operation, [`run`], states the five items of PROC-2:
//!
//! - Program: the program of `on_stuck` in the config file, which the
//!   operating system finds on the daemon's `PATH`. The person who runs the
//!   daemon writes the config file, so deadband trusts the program as much
//!   as that person.
//! - Arguments: the remaining words, each passed as a separate value. No
//!   shell reads them.
//! - Environment: the program inherits the daemon's whole environment.
//! - Streams and deadline: the program reads the caller's bytes on standard
//!   input, and deadband discards its standard output and error. The
//!   deadline is the timeout the caller passes. When it passes, `run` calls
//!   the caller's `on_timeout` once and then keeps waiting until the program
//!   exits.
//! - End: crumbkit_process starts the program in a process group of its own
//!   and reaps it. deadband does not signal the program past its deadline.
//!   Once the program exits, crumbkit_process kills every process left in
//!   its group, such as a helper that the program started in the
//!   background, and returns within REAP_GRACE plus DRAIN_GRACE. A
//!   cancelled `cancel` kills the whole group at once; the daemon cancels
//!   it when it stops serving.

use std::io;
use std::time::Duration;

use crumbkit_process::{
    Cancel, Capture, Input, Outcome, RunError, RunOptions, Scope, Status, StopReason, Zeroizing,
};

use super::CommandLine;

/// How the command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The command exited within its deadline, with this code, or `None`
    /// when a signal ended it.
    Exited(Option<i32>),
    /// The deadline passed before the command exited. `run` returns once it
    /// has exited.
    TimedOut,
    /// The caller's cancel killed the command and its group.
    Stopped,
}

/// Runs `command` with `input` on its standard input, and waits for it.
/// When `timeout` passes first, it calls `on_timeout` once, waits until the
/// command exits, and returns [`Ended::TimedOut`]. When the command exits,
/// every process it left in its process group is killed. When `cancel` is
/// cancelled first, the command and its whole group are killed at once,
/// and `run` returns [`Ended::Stopped`].
///
/// # Errors
///
/// Returns the error of a program that could not start or be waited for.
pub fn run(
    command: &CommandLine,
    input: Vec<u8>,
    timeout: Duration,
    cancel: &Cancel,
    on_timeout: impl Fn() + Send + Sync + 'static,
) -> io::Result<Ended> {
    // no limit: the daemon leaves the on_stuck command running past its
    // deadline and only notes it in its log, discards its output, and
    // stops it through `cancel` when the daemon stops serving.
    let options = RunOptions::new()
        .stdin(Input::Bytes(Zeroizing::new(input)))
        .stdout(Capture::discard())
        .stderr(Capture::discard())
        .scope(Scope::Group)
        .cancel(cancel)
        .overdue(std::time::Instant::now() + timeout, move |_| on_timeout());
    let finished =
        crumbkit_process::run(command.command(), &options).map_err(|error| match error {
            RunError::Start(error) | RunError::Run(error) => error,
            other => io::Error::other(other.to_string()),
        })?;
    if finished.outcome() == Outcome::Stopped(StopReason::Cancelled) {
        return Ok(Ended::Stopped);
    }
    if finished.was_overdue() {
        return Ok(Ended::TimedOut);
    }
    Ok(match finished.outcome() {
        Outcome::Ended(Status::Code(code)) => Ended::Exited(Some(code)),
        _ => Ended::Exited(None),
    })
}
