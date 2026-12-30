//! Telling the daemon about a job that starts now, without asking it to admit
//! the job.
//!
//! The client sends the [`Request::Seat`] that a lease sends to a restarted
//! daemon, with an age of zero. The daemon counts the job at once, past its
//! limits, and sends no answer, so the client waits for none.

use std::path::Path;
use std::time::Duration;

use super::{Lease, Notices, Unasked, connect};
use crate::admit::Threads;
use crate::protocol::{Ago, Job, Request, write_line};

/// The most bytes of a job's command text that [`start`] sends. The daemon
/// refuses a line over [`MAX_LINE`](crate::protocol::MAX_LINE), and the lease
/// would then send the same line again every 100 ms until the job ends. The
/// cut also keeps the line inside the socket's buffer, about 8 KiB on macOS,
/// so a daemon that has stopped reading does not hold the job up.
const MOST_COMMAND_BYTES: usize = 4096;

/// How long the daemon has to take the line.
const TAKE_WITHIN: Duration = Duration::from_secs(2);

/// Tells the daemon at `path` that `job` starts now with `threads` threads,
/// and returns the lease that counts it as running until it ends.
///
/// # Errors
///
/// Returns why the daemon could not be told. No daemon counts the job then.
pub(crate) fn start(
    path: &Path,
    mut job: Job,
    threads: Threads,
    notices: Option<&Notices>,
) -> Result<Lease, Unasked> {
    let end = job.command.floor_char_boundary(MOST_COMMAND_BYTES);
    job.command.truncate(end);
    let stream = connect(path)?;
    let seat = Request::Seat {
        job: job.clone(),
        threads,
        ran: Ago::from_duration(Duration::ZERO),
    };
    stream
        .set_write_timeout(Some(TAKE_WITHIN))
        .and_then(|()| write_line(&mut &stream, &seat))
        .map_err(|_| Unasked::Closed)?;
    Ok(Lease::watched(stream, threads, path, &job, notices))
}
