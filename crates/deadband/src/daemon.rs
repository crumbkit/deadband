//! The per-user daemon: it listens on the socket, samples the probe and the
//! disk that holds the home directory, and starts waiting jobs as
//! [`admit`](crate::admit) allows.
//!
//! The daemon runs one thread that samples the probe every [`SAMPLE_EVERY`]
//! and one thread per connection. Each thread that changes the queue or the
//! pressure starts every job that the admission rule then lets start, under
//! the one lock that guards the queue, and writes
//! [`Reply::Granted`](crate::protocol::Reply::Granted) to that job's client
//! after it releases the lock, as the `reply` module describes. The daemon
//! never starts, stops or signals a job; each client runs its own job.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crumbkit_durable::PathLock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use self::reading::read_machine;
use self::reply::deliver;
use self::timeline::Ended;
use crate::admit::{Limits, Queue, Reading};
use crate::file_id::FileId;
use crate::lock::Poisoned;
use crate::probe::Probe;
use crate::protocol::Job;
use crate::spawn;

mod bind;
mod reading;
mod reply;
mod seat;
mod settings;
#[cfg(test)]
mod tests;
mod timeline;

pub(crate) use self::bind::private_directory;
#[cfg(test)]
pub(crate) use self::bind::refusal_as;
pub use self::bind::{
    Bound, DAEMON_RUNNING, DirectoryFault, SOCKET_DIRECTORY, SOCKET_UNUSABLE, Unbound, bind,
    lock_path, raise_descriptor_limit,
};
pub use self::settings::{Settings, default_max_jobs};

/// How often the daemon samples the probe.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(1);

/// How long the daemon waits for a client to take a reply before it counts
/// the client as gone. The daemon writes every reply with the queue lock
/// released, so this wait never holds the lock.
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

/// How long the daemon waits for a connection's first line before it closes it.
pub const FIRST_LINE_WITHIN: Duration = Duration::from_secs(2);

/// How long the daemon waits after a failed accept before it accepts
/// again, so a lasting failure such as running out of descriptors does not
/// spin a core.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// How many samples pass between two checks of the socket and lock files,
/// which is once a minute at the default sampling interval.
const CHECK_EVERY_SAMPLES: u32 = 60;

/// Where the daemon writes its log lines, which several threads share.
pub type Log = Arc<Mutex<dyn Write + Send>>;

/// A job that waits or runs, with the connection to its client.
#[derive(Debug)]
struct Waiter {
    /// The job as its client described it.
    job: Job,
    /// The connection that the daemon writes the grant to, which a
    /// delivery shares after the queue lock is released.
    stream: Arc<UnixStream>,
    /// When the job asked to start.
    queued: Instant,
}

/// What the threads of the daemon share.
struct State {
    /// The waiting and running jobs.
    queue: Queue<Waiter>,
    /// The latest reading of the machine, or `None` when the probe failed.
    reading: Option<Reading>,
    /// How the daemon admits jobs.
    settings: Settings,
    /// When the daemon started.
    up: Instant,
    /// The jobs that have ended, the oldest first.
    ended: VecDeque<Ended>,
}

impl State {
    /// Returns the state of a daemon that starts now and has no job.
    fn new(settings: Settings, reading: Option<Reading>) -> Self {
        Self {
            queue: Queue::default(),
            reading,
            settings,
            up: std::time::Instant::now(),
            ended: VecDeque::new(),
        }
    }

    /// Returns the limits that the daemon admits jobs within.
    const fn limits(&self) -> Limits {
        Limits {
            max_jobs: self.settings.max_jobs,
            cores: self.settings.cores,
        }
    }
}

/// The state that every thread of the daemon locks.
type Shared = Arc<Mutex<State>>;

/// Locks `shared`, or returns [`Poisoned`] when a thread panicked while it
/// held the lock; crates/deadband/src/lock.rs says why the daemon then stops.
fn lock(shared: &Shared) -> Result<MutexGuard<'_, State>, Poisoned> {
    crate::lock::take_whole(shared)
}

/// Writes `line` to `log` after `deadband: `. A log that cannot be written
/// loses the line.
pub fn note(log: &Log, line: fmt::Arguments<'_>) {
    let mut log = crate::lock::take(log);
    let _ = writeln!(log, "deadband: {line}");
}

/// Serves clients on the listener of `bound` until accepting a connection
/// fails in a way that another try cannot fix, the socket file at the
/// listener's path or the lock file that `bound` holds is gone or replaced,
/// the sampler panics, a thread panicked while it held the state lock, or
/// the operating system refuses the sampler's or a connection's thread, and
/// returns the reason as an error. It samples `probe` every
/// `settings.sample_every`, and checks the socket file and the lock file
/// once every 60 samples.
///
/// A failed accept that can pass, such as running out of descriptors or a
/// client that gave up while it connected, is logged, and the daemon
/// accepts again after 100 ms.
pub fn serve<P: Probe + Clone + Send + 'static>(
    bound: &Bound,
    probe: P,
    settings: Settings,
    log: &Log,
) -> io::Error {
    let listener = &bound.listener;
    let reading = read_machine(&probe, &settings, log, None);
    let every = settings.sample_every;
    let shared: Shared = Arc::new(Mutex::new(State::new(settings, reading)));
    // The sampler stops when `serve` returns and drops `_stop`.
    let (_stop, stopped) = mpsc::channel::<()>();
    let sampler = Arc::clone(&shared);
    let sampler_log = Arc::clone(log);
    let (reason, ends) = mpsc::channel::<String>();
    let ending = Ending::new(listener, Some(Arc::clone(&bound.lock)), reason);
    let sampling = spawn::thread("deadband-sampler", move || {
        sample(&sampler, &probe, &stopped, &sampler_log, ending);
    });
    if let Err(error) = sampling {
        return unstarted("sampler", &error);
    }
    if let Err(error) = listener.set_nonblocking(true) {
        return error;
    }
    loop {
        if let Ok(reason) = ends.try_recv() {
            return io::Error::other(reason);
        }
        if !wait_for_connection(listener, every) {
            continue;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let shared = Arc::clone(&shared);
                // A refused thread drops `stream`, so its client sees the
                // daemon close and starts its job.
                let serving = spawn::thread("deadband-connection", move || {
                    seat::connection(&shared, stream);
                });
                if let Err(error) = serving {
                    return unstarted("connection", &error);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) if passing(&error) => {
                note(
                    log,
                    format_args!("accepting a connection failed: {error}; the daemon tries again"),
                );
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the backoff after a failed accept, whose failure has no event to wait on; ACCEPT_BACKOFF names it"
                )]
                thread::sleep(ACCEPT_BACKOFF);
            }
            Err(error) => return error,
        }
    }
}

/// Samples `probe` every `sample_every` and starts the jobs that the new
/// reading admits, until `stopped` receives or disconnects or `ending`
/// says the daemon should stop. A panic here drops `ending`, and a
/// poisoned state lock sends its reason, and either tells the accept loop
/// to stop.
fn sample(
    shared: &Shared,
    probe: &impl Probe,
    stopped: &mpsc::Receiver<()>,
    log: &Log,
    mut ending: Ending,
) {
    let Ok(every) = lock(shared).map(|state| state.settings.sample_every) else {
        return ending.poisoned();
    };
    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(every) {
        if ending.tick() {
            return;
        }
        let Ok((before, settings)) =
            lock(shared).map(|state| (state.reading, state.settings.clone()))
        else {
            return ending.poisoned();
        };
        let reading = read_machine(probe, &settings, log, Some(before));
        let Ok(mut state) = lock(shared) else {
            return ending.poisoned();
        };
        state.reading = reading;
        let replies = state.grant();
        drop(state);
        deliver(shared, replies);
    }
}

/// Returns why the daemon stops when the operating system refused to start
/// its `what` thread, which `serve` returns as its error.
fn unstarted(what: &str, error: &io::Error) -> io::Error {
    io::Error::other(format!(
        "the {what} thread could not start: {error}, so the daemon stops serving"
    ))
}

/// Reports whether a failed accept can pass, so another try may succeed.
fn passing(error: &io::Error) -> bool {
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
fn wait_for_connection(listener: &UnixListener, within: Duration) -> bool {
    let timeout = Timespec {
        tv_sec: i64::try_from(within.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(within.subsec_nanos()),
    };
    let mut fds = [PollFd::new(listener, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).map_or(true, |ready| ready > 0)
}

/// The daemon's socket file, named by its device and inode.
#[derive(Debug)]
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

/// What the sampler tells the accept loop when the daemon should stop.
#[derive(Debug)]
struct Ending {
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
    fn new(listener: &UnixListener, lock: Option<Arc<PathLock>>, reason: Sender<String>) -> Self {
        Self {
            socket: HeldFile::of(listener),
            lock,
            since_check: 0,
            reason,
        }
    }

    /// Counts one sample, and once every [`CHECK_EVERY_SAMPLES`] checks the
    /// socket file and the lock file.
    fn tick(&mut self) -> bool {
        self.since_check += 1;
        if self.since_check < CHECK_EVERY_SAMPLES {
            return false;
        }
        self.since_check = 0;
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

    /// Sends the reason when a thread panicked while it held the state lock.
    fn poisoned(&self) {
        let _ = self.reason.send(format!(
            "the daemon's state lock is poisoned: {Poisoned}, so the daemon stops serving"
        ));
    }
}

impl Drop for Ending {
    /// Sends the reason when the sampler panics, so the daemon stops and
    /// its clients start their jobs at once.
    fn drop(&mut self) {
        if thread::panicking() {
            let _ = self
                .reason
                .send("the sampler panicked, so the daemon stops serving".to_owned());
        }
    }
}
