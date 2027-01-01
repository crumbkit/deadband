//! Asking the daemon to start a job, waiting while the daemon holds it in
//! its queue, and telling the daemon about a job that starts immediately
//! (`--now`).

use std::io::ErrorKind;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use super::{
    ANSWER_WITHIN, Admission, Deadline, PeerUid, TryAdmission, Unasked, connect, exchange,
    peer_uid, reply, wrong_reply,
};
use crate::admit::{Hold, Threads};
use crate::protocol::{Ask, Job, Reply, Request, write_line};

/// A granted job's open Unix socket connection to the daemon.
///
/// The daemon counts the job as running until [`Lease::end`] or
/// [`Lease::end_status`] sends `Done`, or this value is dropped and shuts
/// down the connection so an inherited descriptor cannot keep the slot open.
#[derive(Debug)]
pub struct Lease {
    /// The open connection to the daemon.
    stream: UnixStream,
    /// The threads the daemon gave the job.
    threads: Threads,
}

impl Lease {
    /// Returns a lease holding `stream` with `threads` threads.
    pub(super) const fn new(stream: UnixStream, threads: Threads) -> Self {
        Self { stream, threads }
    }

    /// Returns the threads the daemon gave the job.
    #[must_use]
    pub const fn threads(&self) -> Threads {
        self.threads
    }

    /// Tells the daemon that the job ended with `exit_code` and shuts down
    /// the connection. A daemon that cannot be told sees the connection
    /// close, which frees the job's place as well.
    pub fn end(mut self, exit_code: Option<i32>) {
        let _ = write_line(
            &mut self.stream,
            &Request::Done {
                exit_code,
                signal: None,
            },
        );
    }

    /// Tells the daemon how the job ended, the exit code or the signal, and
    /// shuts down the connection, as [`Lease::end`] does.
    pub fn end_status(mut self, status: ExitStatus) {
        let _ = write_line(
            &mut self.stream,
            &Request::Done {
                exit_code: status.code(),
                signal: status.signal(),
            },
        );
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// The most bytes of the line that [`start`] sends, whose command text is
/// cut to fit so it stays inside the socket's buffer (8 KiB on macOS).
const MOST_LINE_BYTES: usize = 6 * 1024;

/// Asks the daemon at `path` to start `job`, and waits until it does.
///
/// The daemon must take the `Ask` line and send its first answer within
/// `answer_within`. When the job waits, `queued` receives how many jobs
/// start before it and why the first of them waits. If the daemon closes
/// the connection before granting the job, this returns
/// [`Admission::Open`] with [`Unasked::Closed`] so the job starts at once.
pub fn ask(
    path: &Path,
    job: &Job,
    answer_within: Duration,
    queued: impl FnOnce(usize, Option<Hold>),
) -> Admission {
    ask_checked(path, job, answer_within, queued, peer_uid)
}

/// Asks as [`ask`] does, and reads the owner of the daemon with `peer`.
pub(super) fn ask_checked(
    path: &Path,
    job: &Job,
    answer_within: Duration,
    queued: impl FnOnce(usize, Option<Hold>),
    peer: PeerUid,
) -> Admission {
    match try_ask(path, job, answer_within, queued, peer) {
        Ok(lease) => Admission::Granted(lease),
        Err(unasked) => Admission::Open(unasked),
    }
}

/// Asks once and returns the lease or why there is none.
fn try_ask(
    path: &Path,
    job: &Job,
    answer_within: Duration,
    queued: impl FnOnce(usize, Option<Hold>),
    peer: PeerUid,
) -> Result<Lease, Unasked> {
    let (mut reader, first) = exchange(
        path,
        &Request::Ask(Ask::blocking(job.clone())),
        answer_within,
        peer,
    )?;
    let threads = match first {
        Reply::Granted { threads } => threads,
        Reply::Queued { ahead, held } => {
            queued(ahead, held);
            reader.get_mut().at = None;
            match reply(&mut reader, Duration::ZERO)? {
                Reply::Granted { threads } => threads,
                _ => return Err(wrong_reply()),
            }
        }
        _ => return Err(wrong_reply()),
    };
    let stream = reader.into_inner().stream;
    Ok(Lease::new(stream, threads))
}

/// Asks the daemon at `path` to start `job` without waiting.
///
/// Returns [`TryAdmission::Granted`] when the daemon admits the job at once,
/// [`TryAdmission::Busy`] when the daemon cannot admit it right now, or
/// [`TryAdmission::Open`] when the daemon cannot be asked.
pub fn ask_try(path: &Path, job: &Job, answer_within: Duration) -> TryAdmission {
    ask_try_checked(path, job, answer_within, peer_uid)
}

/// Asks without waiting as [`ask_try`] does, and reads the owner of the
/// daemon with `peer`.
fn ask_try_checked(path: &Path, job: &Job, answer_within: Duration, peer: PeerUid) -> TryAdmission {
    let (reader, first) = match exchange(
        path,
        &Request::Ask(Ask::try_only(job.clone())),
        answer_within,
        peer,
    ) {
        Ok(pair) => pair,
        Err(unasked) => return TryAdmission::Open(unasked),
    };
    match first {
        Reply::Granted { threads } => {
            let stream = reader.into_inner().stream;
            TryAdmission::Granted(Lease::new(stream, threads))
        }
        Reply::Busy { held } => TryAdmission::Busy(Some(held)),
        // An older daemon ignores `try_only` and queues the job; dropping
        // `reader` closes the connection so the daemon removes it at once.
        Reply::Queued { held, .. } => TryAdmission::Busy(held),
        _ => TryAdmission::Open(wrong_reply()),
    }
}

/// Tells the daemon at `path` that `job` starts now with `threads` threads
/// (`deadband run --now`), and returns the lease that counts it as running
/// until it ends.
///
/// # Errors
///
/// Returns why the daemon could not be told. No daemon counts the job then.
pub(crate) fn start(path: &Path, job: Job, threads: Threads) -> Result<Lease, Unasked> {
    let job = fitting(job, threads);
    let stream = connect(path)?;
    let at = Some(std::time::Instant::now() + ANSWER_WITHIN);
    let mut deadline = Deadline { stream, at };
    let request = Request::Now { job, threads };
    write_line(&mut deadline, &request).map_err(|error| match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => Unasked::Silent {
            waited: ANSWER_WITHIN,
        },
        _ => Unasked::Closed,
    })?;
    Ok(Lease::new(deadline.stream, threads))
}

/// Returns `job` with its command text cut so that its `Request::Now` line
/// has at most [`MOST_LINE_BYTES`] bytes.
fn fitting(mut job: Job, threads: Threads) -> Job {
    let command = std::mem::take(&mut job.command);
    let base = Request::Now {
        job: job.clone(),
        threads,
    };
    let mut room = MOST_LINE_BYTES.saturating_sub(line_bytes(&base) + 1);
    for character in command.chars() {
        // The text of one character has 2 quotation marks around it.
        let takes = line_bytes(&character).saturating_sub(2);
        if takes > room {
            break;
        }
        room -= takes;
        job.command.push(character);
    }
    job
}

/// Returns how many bytes `value` takes as JSON.
fn line_bytes<T: serde::Serialize>(value: &T) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |json| json.len())
}
