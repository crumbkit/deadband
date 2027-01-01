//! The lease that a granted job holds, and the thread that keeps the job
//! counted when the daemon goes away.
//!
//! A lease holds one connection to the daemon. One detached thread blocks
//! reading that connection and passes each line about the job's activity to
//! the lease's [`Notices`]. When the read ends, the daemon has gone or
//! closed the connection, so the thread drops the connection, which frees
//! any place the old daemon still counts, and tries once per
//! [`RETRY_EVERY`] to connect and send [`Request::Seat`]. A new daemon then
//! counts the job at once.
//!
//! The read gives up its wait once per [`RECHECK_EVERY`] and starts again.
//! macOS can leave a read asleep when the other end shuts the connection
//! down just as the read goes to sleep, and only a new read then sees the
//! shutdown.
//!
//! This is a soft limit. A new daemon can admit a job in the moment before
//! the running jobs have seated themselves, which lasts at most about one
//! [`RETRY_EVERY`] after it starts listening. Closing that gap would need
//! the daemon to delay every admission after it starts.
//!
//! Nothing here touches the job. The job's own thread never waits for the
//! watcher, and a watcher that cannot start leaves a lease that nothing
//! watches. Such a lease passes one line to its notices, saying that a
//! restarted daemon will not count the job.

use std::fmt;
use std::io::{self, BufRead, BufReader, Read};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::connect;
use crate::admit::Threads;
use crate::probe::ChildUsage;
use crate::protocol::{Ago, Job, MAX_LINE, Reply, Request, write_line};
use crate::spawn;
use crate::stuck::{active_line, still_line, stuck_line};

/// How long the watcher waits before each try to reach a daemon. A daemon
/// that never returns costs one failed connection per this length of time.
const RETRY_EVERY: Duration = Duration::from_millis(100);

/// How long the watcher's read waits before it looks again, which is the
/// most that a wakeup macOS misses can delay the watcher.
const RECHECK_EVERY: Duration = Duration::from_secs(1);

/// How long the watcher waits to write its seat. A daemon that takes no
/// line in this time counts as gone.
const WRITE_WITHIN: Duration = Duration::from_secs(2);

/// The line a lease passes to its notices when nothing can watch its
/// connection.
const UNWATCHED: &str =
    "deadband cannot watch the daemon connection, so a restarted daemon will not count this job";

#[cfg(test)]
mod tests;

/// Where the lines about a job's activity go: that it is stuck, that it is
/// active again, and that its lease cannot be watched. The lease's thread
/// calls it for the first two, so those lines can arrive at any time while
/// the job runs. The job's thread calls it for the third, once, when the
/// lease starts.
#[derive(Clone)]
pub struct Notices(Arc<dyn Fn(&str) + Send + Sync>);

impl Notices {
    /// Returns the notices that pass each line to `tell`.
    pub fn new(tell: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self(Arc::new(tell))
    }

    /// Passes `line` on.
    fn tell(&self, line: &str) {
        (self.0)(line);
    }
}

impl fmt::Debug for Notices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Notices")
    }
}

/// A granted job's connection to the daemon.
#[derive(Debug)]
pub struct Lease {
    /// The connection, which the watcher replaces when the daemon goes.
    seat: Arc<Seat>,
    /// The threads the daemon gave the job.
    threads: Threads,
}

impl Lease {
    /// Returns the lease of `job`, which the daemon at `path` granted just
    /// now on `stream` with `threads` threads, and starts its watcher.
    pub(super) fn watched(
        stream: UnixStream,
        threads: Threads,
        path: &Path,
        job: &Job,
        notices: Option<&Notices>,
    ) -> Self {
        let clone = stream.try_clone();
        let seat = Arc::new(Seat::new(stream));
        let watching = clone.and_then(|read| {
            let watcher = Watcher {
                seat: Arc::clone(&seat),
                path: path.to_owned(),
                job: job.clone(),
                threads,
                started: std::time::Instant::now(),
                notices: notices.cloned(),
            };
            spawn::thread("deadband-lease", move || watcher.run(read))
        });
        // A lease that nothing watches runs the job as it would with no
        // restart, and says so once.
        if watching.is_err()
            && let Some(notices) = notices
        {
            notices.tell(UNWATCHED);
        }
        Self { seat, threads }
    }

    /// Returns the threads the daemon gave the job.
    #[must_use]
    pub const fn threads(&self) -> Threads {
        self.threads
    }

    /// Tells the daemon that the job ended with `exit_code` and closes the
    /// connection. A daemon that cannot be told sees the connection close,
    /// which frees the job's place as well.
    pub fn end(self, exit_code: Option<i32>) {
        self.send_done(exit_code, None, None);
    }

    /// Tells the daemon how the job ended, the exit code or the signal, and
    /// closes the connection, as [`Lease::end`] does.
    pub fn end_status(self, status: ExitStatus) {
        self.send_done(status.code(), status.signal(), None);
    }

    /// Tells the daemon how the job ended, and what the kernel reported of
    /// the job's children, and closes the connection.
    pub fn end_measured(self, status: ExitStatus, usage: Option<ChildUsage>) {
        self.send_done(status.code(), status.signal(), usage);
    }

    /// Writes the `Done` line to the current connection, if the lease has
    /// one, and ends the seat in the same hold of its lock. A failed write
    /// closes the connection all the same. The drop of `self` that follows
    /// finds the seat ended and does nothing.
    fn send_done(self, exit_code: Option<i32>, signal: Option<i32>, usage: Option<ChildUsage>) {
        self.seat.end(Some(&Request::Done {
            exit_code,
            signal,
            usage,
        }));
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.seat.end(None);
    }
}

/// The lease's connection, which the job's thread and the watcher share.
#[derive(Debug)]
pub(super) struct Seat {
    /// Where the lease stands.
    state: Mutex<SeatState>,
    /// Wakes the watcher when the lease ends.
    changed: Condvar,
}

/// Where a lease stands.
#[derive(Debug)]
enum SeatState {
    /// The lease holds this connection.
    Held(UnixStream),
    /// The connection closed, and the watcher looks for a daemon.
    Lost,
    /// The job ended.
    Ended,
}

impl Seat {
    /// Returns a seat that holds `stream`.
    pub(super) const fn new(stream: UnixStream) -> Self {
        Self {
            state: Mutex::new(SeatState::Held(stream)),
            changed: Condvar::new(),
        }
    }

    /// Locks the state through crates/deadband/src/lock.rs, which says why
    /// a poisoned lock is recovered.
    fn lock(&self) -> MutexGuard<'_, SeatState> {
        crate::lock::take(&self.state)
    }

    /// Writes `done` to the connection the seat holds, if it holds one,
    /// shuts the connection down, marks the job as ended and wakes the
    /// watcher, all in one hold of the lock, so the watcher cannot install
    /// a connection between the write and the shutdown. Shutting the
    /// connection down also ends the watcher's blocked read, or its next
    /// [`RECHECK_EVERY`] does, so the watcher's clone cannot keep the
    /// connection open. A seat that has already ended stays as it is.
    pub(super) fn end(&self, done: Option<&Request>) {
        let mut state = self.lock();
        if let SeatState::Held(stream) = &*state {
            if let Some(done) = done {
                let _ = write_line(&mut &*stream, done);
            }
            let _ = stream.shutdown(Shutdown::Both);
        }
        *state = SeatState::Ended;
        self.changed.notify_all();
    }

    /// Reports whether the job has ended.
    fn ended(&self) -> bool {
        matches!(*self.lock(), SeatState::Ended)
    }

    /// Drops the current connection unless the job has ended.
    fn lose(&self) {
        let mut state = self.lock();
        if matches!(*state, SeatState::Held(_)) {
            *state = SeatState::Lost;
        }
    }

    /// Waits for [`RETRY_EVERY`], and returns at once with `true` when the
    /// job has ended.
    fn ended_after_wait(&self) -> bool {
        let state =
            crate::lock::wait_timeout_while(&self.changed, self.lock(), RETRY_EVERY, |state| {
                !matches!(state, SeatState::Ended)
            });
        matches!(*state, SeatState::Ended)
    }

    /// Sends `seat` on `stream` and makes `stream` the current connection,
    /// and returns `true`. It closes `stream` and returns `false` when the
    /// job has ended or the write fails. The check, the write and the change
    /// of state happen in one hold of the lock, so [`Seat::end`] runs
    /// either before it, and no daemon hears of the job, or after it, and
    /// the new connection gets the `Done`. The caller sets [`WRITE_WITHIN`] on
    /// `stream` as the timeout of each send, and `write_all` can make
    /// several, so the hold is bounded by [`WRITE_WITHIN`] for each send.
    pub(super) fn install(&self, stream: UnixStream, seat: &Request) -> bool {
        let mut state = self.lock();
        if matches!(*state, SeatState::Ended) || write_line(&mut &stream, seat).is_err() {
            return false;
        }
        *state = SeatState::Held(stream);
        true
    }
}

/// What the detached thread of one lease knows.
struct Watcher {
    /// The connection that it shares with the job's thread.
    seat: Arc<Seat>,
    /// The daemon's socket.
    path: PathBuf,
    /// The job as its client described it.
    job: Job,
    /// The threads of the job's grant.
    threads: Threads,
    /// When the daemon granted the job.
    started: Instant,
    /// Where the lines about the job's activity go.
    notices: Option<Notices>,
}

impl Watcher {
    /// Blocks on the connection until it closes, seats the job again on
    /// the next daemon, and repeats until the job ends.
    fn run(self, mut read: UnixStream) {
        loop {
            // This replaces the first answer's read timeout. macOS refuses
            // this call once the peer has closed, and the read then returns
            // at once.
            let _ = read.set_read_timeout(Some(RECHECK_EVERY));
            self.listen(read);
            // Both handles of the old connection close before this point, so
            // the old daemon has freed the place before a new connection
            // opens.
            self.seat.lose();
            match self.seat_again() {
                Some(next) => read = next,
                None => return,
            }
        }
    }

    /// Reads the daemon's lines until the connection closes or the job
    /// ends, and passes the ones about the job's activity to the notices. A
    /// line that cannot be parsed is ignored. Of a line longer than
    /// [`MAX_LINE`], the watcher parses the first [`MAX_LINE`] bytes and one
    /// more, as one line, and reads the rest as further lines. The daemon
    /// never sends such a line. A read that gives up its wait keeps the part
    /// of a line it read, and the next read goes on with it.
    fn listen(&self, read: UnixStream) {
        let mut reader = BufReader::new(read);
        let mut line = Vec::new();
        loop {
            let room = (MAX_LINE + 1).saturating_sub(line.len() as u64);
            match (&mut reader).take(room).read_until(b'\n', &mut line) {
                // The end of the connection.
                Ok(0) => return,
                Ok(_) if line.ends_with(b"\n") || line.len() as u64 > MAX_LINE => {
                    if let Ok(reply) = serde_json::from_slice::<Reply>(&line) {
                        self.tell(&reply);
                    }
                    line.clear();
                }
                // A last line with no newline, which is dropped: the
                // connection has ended, and the next read returns the end.
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if self.seat.ended() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    }

    /// Passes the line that `reply` says to the notices, if it says one.
    fn tell(&self, reply: &Reply) {
        let line = match reply {
            Reply::Stuck {
                quiet,
                again: false,
                busiest,
            } => stuck_line(quiet.duration(), busiest.as_ref()),
            Reply::Stuck {
                quiet,
                again: true,
                busiest,
            } => still_line(quiet.duration(), busiest.as_ref()),
            Reply::Active { quiet } => active_line(quiet.duration()),
            _ => return,
        };
        if let Some(notices) = &self.notices {
            notices.tell(&line);
        }
    }

    /// Tries once per [`RETRY_EVERY`] to seat the job, and returns a handle
    /// of the new connection, or `None` when the job has ended.
    fn seat_again(&self) -> Option<UnixStream> {
        loop {
            if self.seat.ended_after_wait() {
                return None;
            }
            if let Some(read) = self.try_seat() {
                return Some(read);
            }
        }
    }

    /// Connects to the daemon and seats the job on the connection, and
    /// returns a handle to read it, or `None` when any step fails or the job
    /// ended.
    fn try_seat(&self) -> Option<UnixStream> {
        let stream = connect(&self.path).ok()?;
        stream.set_write_timeout(Some(WRITE_WITHIN)).ok()?;
        let read = stream.try_clone().ok()?;
        let seat = Request::Seat {
            job: self.job.clone(),
            threads: self.threads,
            ran: Ago::between(self.started, std::time::Instant::now()),
        };
        self.seat.install(stream, &seat).then_some(read)
    }
}
