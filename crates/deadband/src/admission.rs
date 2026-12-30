//! Admission for a program that starts a job: the steps `deadband run` takes
//! before it starts one, as one call that another program can make.
//!
//! [`admit`] decides the job's lane, asks the daemon whether the job may
//! start, waits while the daemon holds it, and returns an [`Admitted`] that
//! gives the job's parallelism variables. When the daemon cannot be asked,
//! the job starts at once with the default share of the cores, and the line
//! passed to `notify` says why. A daemon that is missing, gone or slow to
//! answer does not block a job: the daemon has 2 seconds to take the request
//! and send its whole first answer. Once the daemon has queued a job,
//! `admit` asks for beats and waits for the grant while a line arrives at
//! least every [`BEAT_SILENCE`](client::BEAT_SILENCE); a daemon of an
//! earlier release sends none, and `admit` then waits with no deadline. The
//! wait cannot be cancelled.
//!
//! The job's `pid` in the daemon's listing is the calling process's id
//! (`std::process::id()`). A program that holds the lease for a child
//! process reports its own pid, not the child's.
//!
//! [`start_now`] starts the job without the wait and tells the daemon that
//! it runs.
//!
//! `admit` writes nothing to a log or to standard error. Each line it has
//! to report goes to the `notify` callback, and the caller chooses where
//! the line goes.

use std::io;
use std::num::NonZeroUsize;
use std::path::Path;
use std::process::ExitStatus;

use crate::admit::{Hold, Lane, Limits, Threads};
pub use crate::client::Notices;
use crate::client::{self, ANSWER_WITHIN, Admission, Lease};
use crate::daemon;
use crate::environment::Environment;
use crate::priority;
use crate::probe::ChildUsage;
use crate::protocol::{Job, Label, job_cwd};
use crate::throttle::{self, NORMAL_NICE};

#[cfg(test)]
mod tests;

/// What a program asks `admit` for: one job to start.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    /// The path of the daemon's socket.
    pub socket: &'a Path,
    /// What deadband read from the environment. The priority file is
    /// matched against `environment.cwd`, so a long-lived program that
    /// starts a job in another directory must pass an `Environment` whose
    /// `cwd` is the job's directory. `environment.preset` records the
    /// parallelism variables the program had when it read its
    /// environment, so a job that is given its own value for one of them
    /// needs that variable in `preset`, or `admit` overwrites it.
    pub environment: &'a Environment,
    /// The number of logical cores, or `None` when it is unknown.
    pub cores: Option<NonZeroUsize>,
    /// The label that `deadband status` shows for the job.
    pub label: &'a str,
    /// The command text that the daemon reads the job's short command from.
    pub command: &'a str,
    /// The workspace that `deadband status` and `deadband top` show for the
    /// job, or `None` to let the daemon find it by walking up from
    /// `environment.cwd` to a directory that holds `.deadband-workspace`.
    pub workspace: Option<&'a str>,
    /// The lane the job waits in, or `None` to take the fast lane when the
    /// priority file matches the job and the normal lane otherwise.
    pub lane: Option<Lane>,
    /// Where the lines that say a job is stuck, or active again, go. Passing
    /// one says that the calling process is the job's parent, so the daemon
    /// watches its process tree. A program that holds the lease for a job
    /// that is not its child passes `None`, and the job is not watched.
    pub notices: Option<&'a Notices>,
}

/// A job that may start, with the lease that counts it as running.
///
/// The job counts as running in the daemon until [`Admitted::end`] is
/// called or this value is dropped, which closes the connection.
#[derive(Debug)]
#[must_use = "dropping an Admitted frees the job's place in the daemon"]
pub struct Admitted {
    /// The daemon's grant, or `None` when the job starts without one.
    lease: Option<Lease>,
    /// The lane the job waits in, or `None` when `admit` asked nothing.
    lane: Option<Lane>,
    /// The variables the job starts with.
    variables: Vec<(&'static str, String)>,
}

impl Admitted {
    /// Returns the lane the job was admitted in, or `None` when the job
    /// runs inside a granted job or bypasses admission, so `admit` asked
    /// nothing.
    #[must_use]
    pub const fn lane(&self) -> Option<Lane> {
        self.lane
    }

    /// Returns the variables to start the job with: the threads in each
    /// parallelism variable that the caller did not set, and
    /// `DEADBAND_HELD` when the daemon granted the job or [`start_now`]
    /// started it. The list is empty
    /// when `admit` asked nothing.
    #[must_use]
    pub fn variables(&self) -> &[(&'static str, String)] {
        &self.variables
    }

    /// Lowers the calling process to nice 5 when the job is in the normal
    /// lane, and reports in one line to `notify` when that fails. A process
    /// that already runs at a higher nice value stays where it is. A job
    /// started afterwards inherits the priority. It does nothing for a job
    /// in the fast lane or one that asked nothing.
    ///
    /// Lowering is the caller's choice, and it lowers the calling process
    /// itself, for the rest of its life: a program that lowers its own
    /// priority should do so in a process of its own, as `deadband run` does.
    pub fn lower_priority(&self, notify: &mut impl FnMut(&str)) {
        if self.lane != Some(Lane::Normal) {
            return;
        }
        if let Err(error) = throttle::lower_own_priority(NORMAL_NICE) {
            notify(&format!(
                "deadband could not lower the job's priority: {error}, so the job runs at its caller's priority"
            ));
        }
    }

    /// Tells the daemon that the job ended with `exit_code`, which is
    /// `None` when a signal ended it or it did not start. It does nothing
    /// when the job holds no lease.
    pub fn end(self, exit_code: Option<i32>) {
        if let Some(lease) = self.lease {
            lease.end(exit_code);
        }
    }

    /// Tells the daemon how the job ended, the exit code or the signal. It
    /// does nothing when the job holds no lease.
    pub fn end_status(self, status: ExitStatus) {
        if let Some(lease) = self.lease {
            lease.end_status(status);
        }
    }

    /// Tells the daemon how the job ended, as [`Admitted::end_status`]
    /// does, and what the kernel reported of the job's children.
    pub fn end_measured(self, status: ExitStatus, usage: Option<ChildUsage>) {
        if let Some(lease) = self.lease {
            lease.end_measured(status, usage);
        }
    }
}

/// Returns the line that says why a job waits behind `ahead` jobs, with
/// `skip`, which says how to skip the wait, at its end.
fn waits(ahead: usize, held: Option<Hold>, skip: &str) -> String {
    let why = held.map_or_else(
        || "for headroom".to_owned(),
        |hold| format!("because {hold}"),
    );
    match ahead {
        0 => format!("the job waits {why}, and no other job waits ahead of it{skip}"),
        1 => format!("the job waits {why}, and 1 job waits ahead of it{skip}"),
        n => format!("the job waits {why}, and {n} jobs wait ahead of it{skip}"),
    }
}

/// Returns the lane of the job: the one the caller named, or the fast lane
/// when the priority file matches the job. A priority file that cannot be
/// read matches nothing, and `notify` receives why.
fn lane_of(asked: &Asked<'_>, notify: &mut impl FnMut(&str)) -> Lane {
    if let Some(lane) = asked.lane {
        return lane;
    }
    let environment = asked.environment;
    let Some(file) = environment.priority_file() else {
        return Lane::Normal;
    };
    let words = match crate::files::read_to_string(&file) {
        Ok(words) => words,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Lane::Normal,
        Err(error) => {
            notify(&format!(
                "deadband could not read {}: {error}, so the job takes the normal lane",
                file.display()
            ));
            return Lane::Normal;
        }
    };
    priority::lane(
        &words,
        asked.label,
        environment.cwd.as_deref(),
        environment.home.as_deref(),
    )
}

/// Asks the daemon to admit the job `asked` describes, and waits until it
/// does.
///
/// When the daemon cannot be asked, the job starts at once and `notify`
/// receives why in one line. A job that starts without a grant still gets
/// the default share of the cores: the cores divided by the default most
/// jobs, at least 1 thread, and one more thread in the fast lane. On a
/// machine with 4 or fewer cores the default allows one job at once, so the
/// share is every core. A job inside a granted job, or one that asks to
/// bypass admission, starts at once: `admit` asks nothing, reports nothing
/// and returns no lease, lane or variables.
pub fn admit(asked: &Asked<'_>, notify: &mut impl FnMut(&str)) -> Admitted {
    admit_saying(asked, "", notify)
}

/// Admits a job as [`admit`] does, and ends the line that says why the job
/// waits with `skip`, which says how a person skips the wait.
pub(crate) fn admit_saying(
    asked: &Asked<'_>,
    skip: &str,
    notify: &mut impl FnMut(&str),
) -> Admitted {
    if asks_nothing(asked.environment) {
        return UNASKED;
    }
    let lane = lane_of(asked, notify);
    let job = job(asked, lane);
    let queued = |ahead: usize, held: Option<Hold>| notify(&waits(ahead, held, skip));
    let lease = match client::ask_noticed(asked.socket, &job, ANSWER_WITHIN, queued, asked.notices)
    {
        Admission::Granted(lease) => Some(lease),
        Admission::Open(unasked) => {
            notify(&format!("{unasked}, so the job starts now"));
            None
        }
    };
    let environment = asked.environment;
    let variables = match &lease {
        Some(lease) => environment.job_variables(lease.threads().get(), true),
        None => environment.job_variables(default_threads(asked, lane).get(), false),
    };
    Admitted {
        lease,
        lane: Some(lane),
        variables,
    }
}

/// Starts the job `asked` describes at once, whatever the load, the queue or
/// the free disk is, and tells the daemon that it runs.
///
/// The daemon counts the job as running, past its most jobs if need be, so
/// the jobs that wait see its place and its threads. The job gets the threads
/// of a job that starts without a grant, and `DEADBAND_HELD`, so a
/// `deadband run` inside it does not wait either. When the daemon cannot be
/// told, the job starts all the same and `notify` receives why in one line.
/// A job inside a granted job, or one that asks to bypass admission, starts
/// as [`admit`] starts it.
pub fn start_now(asked: &Asked<'_>, notify: &mut impl FnMut(&str)) -> Admitted {
    if asks_nothing(asked.environment) {
        return UNASKED;
    }
    let lane = lane_of(asked, notify);
    let threads = default_threads(asked, lane);
    let lease = match client::start(asked.socket, job(asked, lane), threads, asked.notices) {
        Ok(lease) => Some(lease),
        Err(untold) => {
            notify(&format!("{untold}, so no daemon counts the job"));
            None
        }
    };
    Admitted {
        lease,
        lane: Some(lane),
        variables: asked.environment.job_variables(threads.get(), true),
    }
}

/// The job that starts at once and that the daemon hears nothing of.
const UNASKED: Admitted = Admitted {
    lease: None,
    lane: None,
    variables: Vec::new(),
};

/// Reports whether a job in `environment` starts without the daemon: it runs
/// inside a granted job, or its caller bypasses admission.
const fn asks_nothing(environment: &Environment) -> bool {
    environment.held || environment.bypass
}

/// Returns the threads of a job that starts without a grant: its share of
/// the cores under the default most jobs.
fn default_threads(asked: &Asked<'_>, lane: Lane) -> Threads {
    let limits = Limits {
        max_jobs: daemon::default_max_jobs(asked.cores),
        cores: asked.cores,
        reserve_lanes: false,
    };
    limits.parallelism(lane)
}

/// Returns the job that `asked` describes in `lane`, as the daemon hears of
/// it.
fn job(asked: &Asked<'_>, lane: Lane) -> Job {
    Job {
        label: Label::new(asked.label),
        pid: std::process::id(),
        command: asked.command.to_owned(),
        lane,
        watched: asked.notices.is_some(),
        cwd: asked.environment.cwd.as_deref().map(job_cwd),
        workspace: asked.workspace.map(Label::new),
        short: None,
        id: None,
        beats: true,
    }
}
