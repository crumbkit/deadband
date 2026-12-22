//! Runs the `on_stuck` command of the daemon's config file when a job becomes
//! stuck, and stops the commands that still run when the daemon stops
//! serving.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crumbkit_process::Cancel;
use serde::Serialize;

use super::super::{Log, note};
use crate::job::CommandLine;
use crate::job::on_stuck::{self, Ended};
use crate::protocol::OutsideJobs;
use crate::spawn;

/// The most `on_stuck` commands that run at once. A job that becomes stuck
/// while this many run gets none, and the log says so in one line.
const MAX_ON_STUCK: usize = 8;

/// How long [`Stopper`] waits for the commands it stopped to be reaped.
/// crumbkit_process kills a cancelled command's group at once and returns
/// within REAP_GRACE plus DRAIN_GRACE, about 2 seconds.
const STOP_WITHIN: Duration = Duration::from_secs(3);

/// What `on_stuck` reads on its standard input, as one JSON object.
#[derive(Serialize)]
struct Input<'a> {
    /// The job's label.
    label: &'a str,
    /// How long the job has shown no activity, in seconds.
    quiet_seconds: u64,
    /// The processes outside the jobs, or `null` when they could not be read.
    busiest: Option<&'a OutsideJobs>,
}

/// The commands that run, and the cancel that stops them all.
#[derive(Default)]
struct Running {
    /// How many commands run.
    count: Mutex<usize>,
    /// Told each time a command ends.
    ended: Condvar,
    /// Cancelled when the daemon stops serving.
    cancel: Cancel,
}

impl Running {
    /// Locks the count. A thread that panicked while it held the lock left
    /// a whole number, because each change to it is one step.
    fn count(&self) -> MutexGuard<'_, usize> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One of the [`MAX_ON_STUCK`] places, which it frees when it is dropped,
/// so a run that ends and a thread that is refused each free their place.
struct Place(Arc<Running>);

impl Place {
    /// Takes a place, or returns `None` when all are taken.
    fn take(running: &Arc<Running>) -> Option<Self> {
        let mut count = running.count();
        if *count >= MAX_ON_STUCK {
            return None;
        }
        *count += 1;
        Some(Self(Arc::clone(running)))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *self.0.count() -= 1;
        self.0.ended.notify_all();
    }
}

/// Stops every `on_stuck` command that still runs when it is dropped: it
/// kills each command's process group, and waits at most [`STOP_WITHIN`]
/// for the commands to be reaped. A command that would start later starts
/// no process. `serve` holds one, so every return of `serve` stops the
/// commands before the daemon's process ends; a crash does not.
pub(in crate::daemon) struct Stopper(Arc<Running>);

impl Drop for Stopper {
    fn drop(&mut self) {
        self.0.cancel.cancel();
        let count = self.0.count();
        let _ = self
            .0
            .ended
            .wait_timeout_while(count, STOP_WITHIN, |count| *count > 0);
    }
}

/// Starts `on_stuck`, at most [`MAX_ON_STUCK`] at once.
pub(super) struct Hooks {
    /// The command, or `None` when the config names none.
    command: Option<CommandLine>,
    /// How long one run may take before the log says it is late.
    within: Duration,
    /// The daemon's log.
    log: Log,
    /// The commands that run.
    running: Arc<Running>,
}

impl Hooks {
    /// Returns the hooks that run `command`.
    pub(super) fn new(command: Option<CommandLine>, within: Duration, log: &Log) -> Self {
        Self {
            command,
            within,
            log: Arc::clone(log),
            running: Arc::new(Running::default()),
        }
    }

    /// Returns the stopper of the commands these hooks start.
    pub(super) fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.running))
    }

    /// Runs the command on a thread of its own, so a slow command holds up
    /// no sample. Its failure is one log line. deadband signals it only
    /// when the [`Stopper`] is dropped.
    pub(super) fn run(&self, label: &str, quiet: Duration, busiest: Option<&OutsideJobs>) {
        let Some(command) = &self.command else {
            return;
        };
        let Some(place) = Place::take(&self.running) else {
            note(
                &self.log,
                format_args!(
                    "{MAX_ON_STUCK} on_stuck commands are running, so the daemon starts none for {label}"
                ),
            );
            return;
        };
        let input = serde_json::to_vec(&Input {
            label,
            quiet_seconds: quiet.as_secs(),
            busiest,
        })
        .unwrap_or_default();
        let command = command.clone();
        let within = self.within;
        let cancel = self.running.cancel.clone();
        let log = Arc::clone(&self.log);
        let started = spawn::thread("deadband-on-stuck", move || {
            let _place = place;
            let late = Arc::clone(&log);
            let ended = on_stuck::run(&command, input, within, &cancel, move || {
                note(
                    &late,
                    format_args!(
                        "the on_stuck command has run past its deadline; the daemon leaves it running"
                    ),
                );
            });
            match ended {
                Ok(Ended::Exited(Some(0)) | Ended::TimedOut) => {}
                Ok(Ended::Stopped) => note(
                    &log,
                    format_args!("the daemon stopped the on_stuck command as it stopped serving"),
                ),
                Ok(Ended::Exited(code)) => note(
                    &log,
                    format_args!("the on_stuck command failed with exit code {code:?}"),
                ),
                Err(error) => note(
                    &log,
                    format_args!(
                        "the on_stuck command {} could not start: {error}",
                        command.program
                    ),
                ),
            }
        });
        if let Err(error) = started {
            note(
                &self.log,
                format_args!("the on_stuck command for {label} could not start: {error}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::Hooks;
    use crate::daemon::Log;
    use crate::job::CommandLine;

    #[test]
    fn an_on_stuck_whose_thread_cannot_start_is_one_log_line_and_frees_its_place() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let log: Log = written.clone();
        let hooks = Hooks::new(
            Some(CommandLine::of(&["true"])),
            Duration::from_secs(5),
            &log,
        );
        crate::spawn::refuse("deadband-on-stuck");
        hooks.run("cargo", Duration::from_secs(300), None);
        crate::spawn::allow();
        let text = String::from_utf8(written.lock().expect("the log").clone()).expect("UTF-8");
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("could not start"), "{text}");
        assert_eq!(*hooks.running.count(), 0);
    }

    #[test]
    fn an_on_stuck_thread_that_ends_normally_frees_its_place() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let hooks = Hooks::new(
            Some(CommandLine::of(&["true"])),
            Duration::from_secs(5),
            &log,
        );
        hooks.run("cargo", Duration::from_secs(300), None);
        let (done, finished) = std::sync::mpsc::channel();
        let running = Arc::clone(&hooks.running);
        std::thread::spawn(move || {
            while *running.count() != 0 {
                std::thread::yield_now();
            }
            let _ = done.send(());
        });
        assert!(finished.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}
