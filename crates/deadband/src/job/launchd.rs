//! Asks launchd about deadband's launch agent and loads or unloads it, by
//! running `/bin/launchctl`. It reads the per-user temporary directory from
//! the probe's `confstr` call, which starts no process. With the other
//! operations of the parent module, these are operations of the module that
//! starts processes (PROC-1).
//!
//! Each run states the five items of PROC-2:
//!
//! - Program: `/bin/launchctl`, by absolute path.
//! - Arguments: fixed words, the launchd domain or service target, and the
//!   plist's path, each passed as a separate value. No shell reads them.
//! - Environment: the program inherits deadband's whole environment.
//! - Streams and deadline: the program reads nothing on standard input, and
//!   deadband keeps the last 64 KiB of its standard output and of its
//!   standard error to report a failure. The deadline is
//!   60 seconds (`LAUNCHCTL_DEADLINE`): launchctl only asks launchd and returns, and
//!   `bootout` waits for the service to exit, which launchd forces after
//!   its exit timeout.
//! - End: crumbkit_process runs the program in deadband's own process
//!   group, waits for it and reaps it. A run that passes its deadline is
//!   stopped and fails, and the person at the terminal sees the failure.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crumbkit_process::{Capture, Input, Outcome, RunError, RunOptions, Scope, Status};

#[cfg(test)]
mod tests;

/// The exit code of `launchctl print` for a service that launchd has not
/// loaded.
const NOT_LOADED: i32 = 113;

/// How long one launchctl run may take before deadband stops it and the
/// run fails. `launchctl print` and `bootstrap` return as soon as launchd
/// answers. `bootout` waits for the service to exit, and launchd sends
/// SIGKILL to a service that has not exited after its exit timeout, which
/// deadband's plist leaves at the system's default. deadband takes a run
/// that lasts 60 seconds to be stuck.
const LAUNCHCTL_DEADLINE: Duration = Duration::from_secs(60);

/// The most bytes of each output stream that deadband keeps from one
/// launchctl run: the last ones, which hold the error.
const OUTPUT_LIMIT: usize = 64 * 1024;

/// What one run printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Printed {
    /// The exit code, or `None` when a signal ended the program.
    code: Option<i32>,
    /// The last [`OUTPUT_LIMIT`] bytes of standard output.
    stdout: Vec<u8>,
    /// The last [`OUTPUT_LIMIT`] bytes of standard error.
    stderr: Vec<u8>,
}

/// A launchctl run that failed, or a per-user temporary directory that the
/// system has no value for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// The command line that failed, such as `launchctl bootstrap gui/501`.
    pub command: String,
    /// What the program printed, or why it could not start.
    pub detail: String,
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.command, self.detail)
    }
}

/// What deadband asks of launchd, behind a trait so tests use a fake.
pub trait Launchd: fmt::Debug + Send + Sync {
    /// Returns the per-user temporary directory that
    /// `getconf DARWIN_USER_TEMP_DIR` prints.
    ///
    /// # Errors
    ///
    /// Returns [`Failed`] when the system has no value.
    fn temp_dir(&self) -> Result<PathBuf, Failed>;

    /// Reports whether launchd has loaded the service `target`, such as
    /// `gui/501/io.github.crumbkit.deadband`.
    ///
    /// # Errors
    ///
    /// Returns [`Failed`] when launchctl fails for another reason.
    fn is_loaded(&self, target: &str) -> Result<bool, Failed>;

    /// Loads the agent at `plist` into `domain`, such as `gui/501`.
    ///
    /// # Errors
    ///
    /// Returns [`Failed`] when launchctl fails.
    fn bootstrap(&self, domain: &str, plist: &Path) -> Result<(), Failed>;

    /// Unloads the service `target`, which stops its daemon.
    ///
    /// # Errors
    ///
    /// Returns [`Failed`] when launchctl fails.
    fn bootout(&self, target: &str) -> Result<(), Failed>;

    /// Waits [`PAUSE`] before the next poll: the next [`Launchd::is_loaded`]
    /// while a booted-out daemon exits, or the next ask of a freshly loaded
    /// daemon's socket.
    fn pause(&self);

    /// Returns the time now. The service commands read it to end each wait
    /// at its deadline, so a slow poll shortens the wait and does not
    /// lengthen it.
    fn now(&self) -> Instant;
}

/// How long [`Launchd::pause`] waits between two polls.
pub const PAUSE: Duration = Duration::from_millis(100);

/// The launchd of the machine deadband runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl Launchd for System {
    fn temp_dir(&self) -> Result<PathBuf, Failed> {
        crate::probe::user_temp_dir().ok_or_else(|| Failed {
            command: "confstr _CS_DARWIN_USER_TEMP_DIR".to_owned(),
            detail: "it returned no value".to_owned(),
        })
    }

    fn is_loaded(&self, target: &str) -> Result<bool, Failed> {
        let words = ["print", target];
        let output = output("/bin/launchctl", &words, LAUNCHCTL_DEADLINE)?;
        loaded_from(output.code).ok_or_else(|| failed("/bin/launchctl", &words, &output))
    }

    fn bootstrap(&self, domain: &str, plist: &Path) -> Result<(), Failed> {
        let plist = plist.to_string_lossy();
        launchctl(&["bootstrap", domain, &plist])
    }

    fn bootout(&self, target: &str) -> Result<(), Failed> {
        launchctl(&["bootout", target])
    }

    fn pause(&self) {
        #[expect(
            clippy::disallowed_methods,
            reason = "launchd sends no event when a booted-out service has exited or a loaded one has bound its socket, so install polls launchctl print and the socket; PAUSE names the wait"
        )]
        std::thread::sleep(PAUSE);
    }

    fn now(&self) -> Instant {
        std::time::Instant::now()
    }
}

/// Returns what an exit code of `launchctl print` says: `Some(true)` for a
/// loaded service, `Some(false)` for one that launchd has not loaded, and
/// `None` for a failure.
fn loaded_from(code: Option<i32>) -> Option<bool> {
    match code {
        Some(0) => Some(true),
        Some(NOT_LOADED) => Some(false),
        _ => None,
    }
}

/// Runs `/bin/launchctl` with `words` and returns `Ok` when it succeeds.
fn launchctl(words: &[&str]) -> Result<(), Failed> {
    let output = output("/bin/launchctl", words, LAUNCHCTL_DEADLINE)?;
    if output.code == Some(0) {
        Ok(())
    } else {
        Err(failed("/bin/launchctl", words, &output))
    }
}

/// Runs `program` with `words` and returns the last [`OUTPUT_LIMIT`] bytes
/// of each stream it printed. A run that has not exited `within` after it
/// starts is stopped and fails.
fn output(program: &str, words: &[&str], within: Duration) -> Result<Printed, Failed> {
    #[expect(
        clippy::disallowed_methods,
        reason = "crates/deadband/src/job/launchd.rs builds the launchctl command that crumbkit_process::run starts; the module states PROC-2's items"
    )]
    let mut command = Command::new(program);
    command.args(words);
    let options = RunOptions::new()
        .stdin(Input::Null)
        .stdout(Capture::tail(OUTPUT_LIMIT))
        .stderr(Capture::tail(OUTPUT_LIMIT))
        .scope(Scope::Child)
        .deadline(std::time::Instant::now() + within);
    let finished = crumbkit_process::run(command, &options).map_err(|error| Failed {
        command: command_line(program, words),
        detail: match error {
            RunError::Start(error) => format!("it could not start: {error}"),
            RunError::Run(error) => format!("it could not be waited for: {error}"),
            other => other.to_string(),
        },
    })?;
    if finished.outcome() == Outcome::TimedOut {
        return Err(Failed {
            command: command_line(program, words),
            detail: format!(
                "it ran past its deadline of {} seconds, so deadband stopped it",
                within.as_secs_f64()
            ),
        });
    }
    let code = match finished.status() {
        Some(Status::Code(code)) => Some(code),
        _ => None,
    };
    let (stdout, stderr) = finished.into_output();
    Ok(Printed {
        code,
        stdout: stdout.into_bytes(),
        stderr: stderr.into_bytes(),
    })
}

/// Returns the failure of a run that printed `output`.
fn failed(program: &str, words: &[&str], output: &Printed) -> Failed {
    let printed = [&output.stderr, &output.stdout]
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .find(|text| !text.is_empty());
    let status = output.code.map_or_else(
        || "a signal ended it".to_owned(),
        |code| format!("it exited with {code}"),
    );
    Failed {
        command: command_line(program, words),
        detail: printed.map_or(status.clone(), |text| format!("{status}: {text}")),
    }
}

/// Returns `program` and `words` as one line, with the program's name
/// alone.
fn command_line(program: &str, words: &[&str]) -> String {
    let name = Path::new(program).file_name().map_or_else(
        || program.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    std::iter::once(name.as_str())
        .chain(words.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}
