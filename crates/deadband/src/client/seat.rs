//! Telling the daemon about a job that starts now, without asking it to admit
//! the job.
//!
//! The client sends the [`Request::Seat`] that a lease sends to a restarted
//! daemon, with an age of zero. The daemon counts the job at once, past its
//! limits, and sends no answer, so the client waits for none.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use super::{Deadline, Lease, Notices, Unasked, connect};
use crate::admit::Threads;
use crate::protocol::{Ago, Job, Request, write_line};

#[cfg(test)]
mod tests;

/// The most bytes of the line that [`start`] sends, whose command text is cut
/// to fit. The line then stays inside the socket's buffer, which is 8 KiB on
/// macOS, so a daemon that has stopped reading does not hold the job up. It
/// also stays under [`MAX_LINE`](crate::protocol::MAX_LINE), over which the
/// daemon refuses a line and the lease would send it again every 100 ms until
/// the job ends. Only a working directory made of control characters can pass
/// this limit, by less than 1 KiB, because each byte of it takes 6 bytes.
const MOST_LINE_BYTES: usize = 6 * 1024;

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
    job: Job,
    threads: Threads,
    notices: Option<&Notices>,
) -> Result<Lease, Unasked> {
    let job = fitting(job, threads);
    let stream = tell(connect(path)?, &seat(&job, threads), TAKE_WITHIN)?;
    Ok(Lease::watched(stream, threads, path, &job, notices))
}

/// Returns the line that says that `job` starts now.
fn seat(job: &Job, threads: Threads) -> Request {
    Request::Seat {
        job: job.clone(),
        threads,
        ran: Ago::from_duration(Duration::ZERO),
    }
}

/// Returns `job` with its command text cut so that its line has at most
/// [`MOST_LINE_BYTES`] bytes. JSON writes a quotation mark in 2 bytes and most
/// control characters in 6, so the cut counts the bytes of the line.
fn fitting(mut job: Job, threads: Threads) -> Job {
    let command = std::mem::take(&mut job.command);
    let mut room = MOST_LINE_BYTES.saturating_sub(line_bytes(&seat(&job, threads)) + 1);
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

/// Sends `seat` on `stream`, which the daemon must take within `within`, and
/// returns the connection.
fn tell(stream: UnixStream, seat: &Request, within: Duration) -> Result<UnixStream, Unasked> {
    let at = Some(std::time::Instant::now() + within);
    let mut stream = Deadline { stream, at };
    write_line(&mut stream, seat).map_err(|error| match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => Unasked::Silent { waited: within },
        _ => Unasked::Closed,
    })?;
    Ok(stream.stream)
}
