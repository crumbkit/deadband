//! The messages that a client and the daemon exchange over the socket, one
//! JSON object per line.
//!
//! A client opens one connection per request. `run` sends [`Request::Ask`],
//! reads [`Reply::Granted`] or [`Reply::Queued`] (or [`Reply::Busy`] for
//! `run --try`) and then, if it waited, [`Reply::Granted`], which carries
//! the job's threads, keeps the connection open while its job runs, and
//! sends [`Request::Done`] when the job ends.
//! The daemon counts the job as running until that line arrives or the
//! connection closes. `run --now` sends [`Request::Now`] without waiting for
//! a reply and keeps the connection open while its job runs. `status` sends
//! [`Request::Status`] and reads [`Reply::Jobs`]. `top` sends
//! [`Request::Timeline`] once a second and reads [`Reply::Timeline`].

use std::io::{self, BufRead, Read, Write};
use std::path::Path;

#[cfg(feature = "cli")]
use schemars::JsonSchema;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};

use crate::admit::{Hold, JobId, Threads};

#[cfg(test)]
mod tests;
mod timeline;

pub use self::timeline::{
    Ago, Exit, JobRecord, JobState, LABEL_BYTES, Label, SHORT_BYTES, Short, Timeline,
};

/// The longest line, in bytes, that either side reads. A longer line is
/// refused as malformed, so a peer cannot make the reader hold an unbounded
/// line in memory.
pub const MAX_LINE: u64 = 64 * 1024;

/// Validates that `value` is a JSON object whose `label`, when present,
/// holds no control characters.
fn check_job_object(value: &serde_json::Value) -> Result<(), &'static str> {
    if !value.is_object() {
        return Err("a job is not a JSON object");
    }
    let label = value.get("label").and_then(serde_json::Value::as_str);
    if label.is_some_and(|text| text.chars().any(char::is_control)) {
        return Err("a job's label holds a control character");
    }
    Ok(())
}

/// Reads the job of a [`Request`], and refuses one that is not a JSON
/// object or whose label holds a control character, so the line that
/// carries it is malformed. A job written as an array is refused because
/// its label has no name to check. A daemon closes the connection of a
/// malformed first line, and the client then starts its job at once. A
/// [`Reply::Jobs`] reads each job's label with [`Label::new`], which
/// replaces each control character with a space, so a client still lists
/// the jobs of an older daemon that accepted one.
fn checked_job<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Job, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    check_job_object(&value).map_err(D::Error::custom)?;
    Job::deserialize(value).map_err(D::Error::custom)
}

/// Reads an [`Ask`] request with the same object and label checks as
/// [`checked_job`].
fn checked_ask<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Ask, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    check_job_object(&value).map_err(D::Error::custom)?;
    Ask::deserialize(value).map_err(D::Error::custom)
}

/// What a client sends in [`Request::Ask`].
///
/// The `job` fields flatten into the JSON object and `try_only` is omitted
/// when false, so older clients and older daemons remain wire-compatible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// The job to start.
    #[serde(flatten)]
    pub job: Job,
    /// When true, the daemon answers [`Reply::Busy`] at once instead of
    /// queueing the job if it cannot start immediately.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub try_only: bool,
}

impl Ask {
    /// Returns a blocking ask for `job`.
    #[must_use]
    pub const fn blocking(job: Job) -> Self {
        Self {
            job,
            try_only: false,
        }
    }

    /// Returns a non-blocking (`--try`) ask for `job`.
    #[must_use]
    pub const fn try_only(job: Job) -> Self {
        Self {
            job,
            try_only: true,
        }
    }
}

/// A job, as a client describes it and the daemon lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "cli", derive(JsonSchema))]
pub struct Job {
    /// The label that `--label` gave, or the program's name. A request whose
    /// label holds a control character, such as a line feed, is refused,
    /// and a listed label has each control character replaced by a space.
    #[cfg_attr(feature = "cli", schemars(with = "String"))]
    pub label: Label,
    /// The process ID of the `deadband run` that asked for the job.
    pub pid: u32,
    /// The job's command line, with its words joined by spaces.
    pub command: String,
    /// The working directory of the job, at most 1 KiB. An older client
    /// sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The workspace the job runs in. A program that embeds deadband may
    /// name it, and otherwise the daemon finds it from `cwd`. It is `None`
    /// outside a workspace, and an older daemon sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Label>,
    /// The job's short command, which the daemon computes from `command`
    /// when the job arrives and replaces whatever a client sent. An older
    /// daemon sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<Short>,
    /// The job's number in the daemon's queue, which tells apart two jobs
    /// that report one `pid`. The daemon sets it when it lists the job and
    /// ignores whatever a client sent. A client and an older daemon send
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "cli", schemars(with = "Option<u64>"))]
    pub id: Option<JobId>,
}

/// The most bytes of a job's working directory that a client sends, which
/// keeps the line that asks for a job bounded.
pub const MAX_CWD: usize = 1024;

/// Returns the text that a client sends for the working directory `path`:
/// at most [`MAX_CWD`] bytes, cut on a character boundary.
#[must_use]
pub fn job_cwd(path: &Path) -> String {
    let text = path.to_string_lossy();
    let end = text.floor_char_boundary(MAX_CWD);
    text.get(..end).unwrap_or_default().to_owned()
}

/// What a client asks the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    /// Asks to start a job, waiting for [`Reply::Granted`] unless
    /// `try_only` is set.
    Ask(#[serde(deserialize_with = "checked_ask")] Ask),
    /// Tells the daemon that a job starts immediately without waiting
    /// (`deadband run --now`). It has no reply, and the connection stays
    /// open while the job runs. Also accepts the older `"seat"` tag so
    /// older clients are counted without retrying.
    #[serde(alias = "seat")]
    Now {
        /// The job as its client described it.
        #[serde(deserialize_with = "checked_job")]
        job: Job,
        /// The threads the job runs with.
        #[serde(rename = "jobs")]
        threads: Threads,
    },
    /// Asks for the running and waiting jobs.
    Status,
    /// Says that the granted job ended.
    Done {
        /// The job's exit code, or `None` when a signal ended it or it did
        /// not start.
        exit_code: Option<i32>,
        /// The signal that ended the job, or `None` when no signal did. An
        /// older client sends no signal, and an older daemon ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<i32>,
    },
    /// Asks for the jobs that `deadband top` draws.
    Timeline,
}

/// What the daemon answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The job may start now, with `threads` threads.
    Granted {
        /// The threads the job may use, which `run` gives the job in its
        /// parallelism variables.
        #[serde(rename = "jobs")]
        threads: Threads,
    },
    /// The job waits, and `ahead` jobs start before it.
    Queued {
        /// How many jobs start before this one.
        ahead: usize,
        /// Why the first waiting job does not start yet, or `None` when the
        /// daemon does not know.
        held: Option<Hold>,
    },
    /// The job cannot start right now, in answer to a non-blocking ask
    /// (`try_only: true`).
    Busy {
        /// Why the job could not start right now.
        held: Hold,
    },
    /// The running and waiting jobs.
    Jobs(Jobs),
    /// The jobs that `deadband top` draws.
    Timeline(Timeline),
}

/// The daemon's running and waiting jobs. The daemon sends each job as a
/// [`Job`], and `deadband status` prints each one as the type that leaves
/// out its command line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "cli", derive(JsonSchema))]
pub struct Jobs<J = Job> {
    /// The most jobs that the daemon lets run at once.
    pub max_jobs: usize,
    /// The running jobs, in the order they started.
    pub running: Vec<J>,
    /// The waiting jobs, the oldest first.
    pub waiting: Vec<J>,
    /// Why the first waiting job does not start yet, or `null` when no job
    /// waits or the daemon does not know.
    #[serde(default)]
    pub held: Option<Hold>,
}

impl<J> Jobs<J> {
    /// Returns the same jobs with each running and waiting job turned by
    /// `each`.
    pub fn map<K>(self, mut each: impl FnMut(J) -> K) -> Jobs<K> {
        Jobs {
            max_jobs: self.max_jobs,
            running: self.running.into_iter().map(&mut each).collect(),
            waiting: self.waiting.into_iter().map(&mut each).collect(),
            held: self.held,
        }
    }
}

/// Writes `message` to `writer` as one JSON line and flushes it.
///
/// # Errors
///
/// Returns the error of a write that failed.
pub fn write_line<T: Serialize>(writer: &mut impl Write, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Reads one JSON line from `reader`, or returns `None` when the peer closed
/// the connection before it sent a line.
///
/// # Errors
///
/// Returns an error of kind [`io::ErrorKind::InvalidData`] for a line that
/// is not a `T` or is longer than [`MAX_LINE`], and the error of a read
/// that failed, such as a timeout.
pub fn read_line<T: DeserializeOwned>(reader: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = Vec::new();
    // One byte past the limit shows that the line is longer than it.
    reader.take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    let too_long = u64::try_from(line.len()).map_or(true, |length| length > MAX_LINE);
    if too_long {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a line is longer than {MAX_LINE} bytes"),
        ));
    }
    serde_json::from_slice(&line)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
