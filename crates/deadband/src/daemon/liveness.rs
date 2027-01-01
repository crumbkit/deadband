//! Tells the daemon when it should stop serving, and when its last reading
//! of the machine is too old to trust.
//!
//! A daemon whose socket file is gone or replaced serves nobody, so it
//! stops. A daemon whose lock file is gone or replaced no longer keeps a
//! second daemon off its socket, so it stops for the same reason. A daemon
//! whose sampler panicked, whose state lock a thread panicked while it
//! held, or that the operating system refuses a thread it needs, grants
//! nobody, so it stops too.
//!
//! When the sampler stalls on a slow probe or hung filesystem mount, the
//! watchdog thread [`age`] detects that the last reading is older than
//! [`stale_after`] and runs admission with no reading (as a failed probe),
//! so a stalled sampler never holds waiting jobs indefinitely.

use std::io;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crumbkit_durable::PathLock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::reply::deliver;
use super::{Log, Shared, State, lock, note};
use crate::admit::Reading;
use crate::file_id::FileId;
use crate::lock::Poisoned;

/// How many samples pass between two checks of the socket and lock files,
/// which is once a minute at the default sampling interval.
const CHECK_EVERY_SAMPLES: u32 = 60;

/// How many sampling intervals old a reading may be before the admission
/// rule counts the probe as failed.
const STALE_AFTER_SAMPLES: u32 = 5;

/// The least time a reading may be old before it counts as stale, so a
/// short sampling interval does not make a busy machine's brief pause
/// discard a fresh reading.
const STALE_FLOOR: Duration = Duration::from_millis(250);

/// Returns how old a reading may be before the admission rule counts the
/// probe as failed, for a sampler that samples every `every`.
pub(super) fn stale_after(every: Duration) -> Duration {
    every.saturating_mul(STALE_AFTER_SAMPLES).max(STALE_FLOOR)
}

impl State {
    /// Reports whether the sampler stored its reading longer ago than
    /// [`stale_after`] allows at `now`.
    pub(super) fn stale(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.read_at) > stale_after(self.settings.sample_every)
    }

    /// Returns the reading that admission may use at `now`. A stale reading
    /// counts as a failed probe, which admits a job once a place is free.
    pub(super) fn fresh_reading(&self, now: Instant) -> Option<&Reading> {
        self.reading.as_ref().filter(|_| !self.stale(now))
    }
}

/// Runs while the daemon serves, until `stopped` receives or disconnects.
/// Once per [`stale_after`] it checks whether the last reading has gone
/// stale; when it has, it starts waiting jobs that a failed probe lets
/// start, checks the socket and lock files with `ending`, and logs one line
/// when the reading first goes stale.
///
/// Only the decisions and the grants happen under the queue lock. The file
/// checks and log line come after the lock is released. A poisoned state
/// lock sends its reason through `ending` and returns.
pub(super) fn age(shared: &Shared, stopped: &Receiver<()>, log: &Log, ending: Ending) {
    let Ok(every) = lock(shared).map(|state| stale_after(state.settings.sample_every)) else {
        return ending.poisoned();
    };
    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(every) {
        let Ok(mut state) = lock(shared) else {
            return ending.poisoned();
        };
        let stale = state.stale(std::time::Instant::now());
        let first_stale = stale && !state.stale_noted;
        let replies = if stale {
            state.stale_noted = true;
            state.grant()
        } else {
            super::reply::Replies::default()
        };
        drop(state);
        deliver(shared, replies);
        if stale && ending.check() {
            return;
        }
        if first_stale {
            note(
                log,
                format_args!(
                    "the probe has not read the machine for over {}, so each job starts once a place is free until it reads again",
                    shown_duration(every)
                ),
            );
        }
    }
}

/// Formats `duration` in whole seconds when it is an exact number of
/// seconds, or in whole milliseconds otherwise.
fn shown_duration(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{}ms", duration.as_millis())
    }
}

/// Returns why the daemon stops when the operating system refused to start
/// its `what` thread, which `serve` returns as its error.
pub(super) fn unstarted(what: &str, error: &io::Error) -> io::Error {
    io::Error::other(format!(
        "the {what} thread could not start: {error}, so the daemon stops serving"
    ))
}

/// Reports whether a failed accept can pass, so another try may succeed.
pub(super) fn passing(error: &io::Error) -> bool {
    [
        Errno::MFILE,
        Errno::NFILE,
        Errno::NOBUFS,
        Errno::NOMEM,
        Errno::CONNABORTED,
        Errno::INTR,
        Errno::AGAIN,
        Errno::PROTO,
    ]
    .contains(&Errno::from_io_error(error).unwrap_or(Errno::INVAL))
}

/// Waits until `listener` has a connection to accept or `within` passes,
/// and reports whether accepting can proceed. A wait that fails reports
/// `true`, so the caller accepts and meets the failure there.
pub(super) fn wait_for_connection(listener: &UnixListener, within: Duration) -> bool {
    let timeout = Timespec {
        tv_sec: i64::try_from(within.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(within.subsec_nanos()),
    };
    let mut fds = [PollFd::new(listener, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).map_or(true, |ready| ready > 0)
}

/// The daemon's socket file, named by its device and inode.
#[derive(Debug, Clone)]
struct HeldFile {
    /// The file's path.
    path: PathBuf,
    /// The file's identity when the daemon named it.
    id: FileId,
}

impl HeldFile {
    /// Names the file that `listener` is bound to, or returns `None` when
    /// the socket has no path or its file cannot be read.
    fn of(listener: &UnixListener) -> Option<Self> {
        let path = listener.local_addr().ok()?.as_pathname()?.to_owned();
        let metadata = std::fs::symlink_metadata(&path).ok()?;
        Some(Self {
            path,
            id: FileId::from(&metadata),
        })
    }

    /// Reports whether the path no longer names this file. A file that
    /// cannot be read for another reason counts as still there.
    fn gone(&self) -> bool {
        match std::fs::symlink_metadata(&self.path) {
            Ok(metadata) => !self.id.is(&metadata),
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        }
    }
}

/// What the sampler and watchdog tell the accept loop when the daemon
/// should stop.
#[derive(Debug, Clone)]
pub(super) struct Ending {
    /// The daemon's socket file, or `None` when it has no path to check.
    socket: Option<HeldFile>,
    /// The lock on the file next to the socket that keeps a second daemon
    /// off it, or `None` when the daemon took no lock.
    lock: Option<Arc<PathLock>>,
    /// The samples since the last check of the socket file.
    since_check: u32,
    /// Where the reason for stopping goes.
    reason: Sender<String>,
}

impl Ending {
    /// Returns the ending for the daemon that serves `listener` and holds
    /// `lock`.
    pub(super) fn new(
        listener: &UnixListener,
        lock: Option<Arc<PathLock>>,
        reason: Sender<String>,
    ) -> Self {
        Self {
            socket: HeldFile::of(listener),
            lock,
            since_check: 0,
            reason,
        }
    }

    /// Checks the socket file and the lock file immediately, sending the
    /// reason and returning `true` when either is gone or replaced.
    pub(super) fn check(&self) -> bool {
        let gone = if self.socket.as_ref().is_some_and(HeldFile::gone) {
            "socket file"
        } else if self
            .lock
            .as_deref()
            .is_some_and(|lock| lock.still_current().is_ok_and(|current| !current))
        {
            "lock file"
        } else {
            return false;
        };
        let _ = self.reason.send(format!(
            "the {gone} is gone or replaced, so the daemon stops serving"
        ));
        true
    }

    /// Counts one sample, and once every [`CHECK_EVERY_SAMPLES`] checks the
    /// socket file and the lock file.
    pub(super) fn tick(&mut self) -> bool {
        self.since_check += 1;
        if self.since_check < CHECK_EVERY_SAMPLES {
            return false;
        }
        self.since_check = 0;
        self.check()
    }

    /// Sends the reason when a thread panicked while it held the state lock.
    pub(super) fn poisoned(&self) {
        let _ = self.reason.send(format!(
            "the daemon's state lock is poisoned: {Poisoned}, so the daemon stops serving"
        ));
    }

    /// Returns a panic guard that tells the accept loop if the sampler
    /// thread panics.
    pub(super) fn sampler_guard(&self) -> SamplerGuard {
        SamplerGuard(self.reason.clone())
    }
}

/// Tells the accept loop when the sampler thread panics, so the daemon
/// stops and its clients start their jobs at once.
#[derive(Debug)]
pub(super) struct SamplerGuard(Sender<String>);

impl Drop for SamplerGuard {
    fn drop(&mut self) {
        if thread::panicking() {
            let _ = self
                .0
                .send("the sampler panicked, so the daemon stops serving".to_owned());
        }
    }
}
