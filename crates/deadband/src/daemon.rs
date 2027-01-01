//! The per-user daemon: it listens on the socket, samples the probe and the
//! disk that holds the home directory, and starts waiting jobs as
//! [`admit`](crate::admit) allows.
//!
//! The daemon runs one thread that samples the probe every [`SAMPLE_EVERY`],
//! a watchdog thread that notices when a reading goes stale, and one thread
//! per connection. Each thread that changes the queue or the pressure starts
//! every job that the admission rule then lets start, under the one lock
//! that guards the queue, and writes
//! [`Reply::Granted`](crate::protocol::Reply::Granted) to that job's client
//! after it releases the lock, as the `reply` module describes. The daemon
//! never starts, stops or signals a job; each client runs its own job.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use self::liveness::{Ending, age, passing, unstarted, wait_for_connection};
use self::reading::read_machine;
use self::reply::deliver;
use self::timeline::Ended;
use crate::admit::{Limits, Queue, Reading};
use crate::lock::Poisoned;
use crate::probe::Probe;
use crate::protocol::Job;
use crate::spawn;

mod bind;
mod liveness;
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
    /// When the sampler last stored `reading`.
    read_at: Instant,
    /// Whether the watchdog has logged that `reading` went stale.
    stale_noted: bool,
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
        let now = std::time::Instant::now();
        Self {
            queue: Queue::default(),
            reading,
            read_at: now,
            stale_noted: false,
            settings,
            up: now,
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
/// the operating system refuses the sampler's, watchdog's or a connection's
/// thread, and returns the reason as an error. It samples `probe` every
/// `settings.sample_every`, and checks the socket file and the lock file
/// once every 60 samples (and whenever the reading goes stale).
///
/// A failed accept that can pass, such as running out of descriptors or a
/// client that gave up while it connected, is logged when failures start
/// and when they clear, and the daemon accepts again after 100 ms.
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
    // The sampler and watchdog stop when `serve` returns and drop their senders.
    let (_stop_sampler, stopped_sampler) = mpsc::channel::<()>();
    let (_stop_age, stopped_age) = mpsc::channel::<()>();
    let (reason, ends) = mpsc::channel::<String>();
    let ending = Ending::new(listener, Some(Arc::clone(&bound.lock)), reason);
    let sampler = Arc::clone(&shared);
    let sampler_log = Arc::clone(log);
    let sampler_ending = ending.clone();
    let sampling = spawn::thread("deadband-sampler", move || {
        sample(
            &sampler,
            &probe,
            &stopped_sampler,
            &sampler_log,
            sampler_ending,
        );
    });
    if let Err(error) = sampling {
        return unstarted("sampler", &error);
    }
    let aged = Arc::clone(&shared);
    let age_log = Arc::clone(log);
    let watching = spawn::thread("deadband-age", move || {
        age(&aged, &stopped_age, &age_log, ending);
    });
    if let Err(error) = watching {
        return unstarted("watchdog", &error);
    }
    if let Err(error) = listener.set_nonblocking(true) {
        return error;
    }
    accept_loop(listener, &shared, every, &ends, log)
}

/// Accepts connections on `listener` until a permanent error occurs or
/// `ends` delivers a stop reason. Logs passing accept failures only when
/// failures start and when they clear.
fn accept_loop(
    listener: &std::os::unix::net::UnixListener,
    shared: &Shared,
    every: Duration,
    ends: &mpsc::Receiver<String>,
    log: &Log,
) -> io::Error {
    let mut accept_failing = false;
    loop {
        if let Ok(reason) = ends.try_recv() {
            return io::Error::other(reason);
        }
        if !wait_for_connection(listener, every) {
            continue;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if accept_failing {
                    accept_failing = false;
                    note(log, format_args!("accepting connections works again"));
                }
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let shared = Arc::clone(shared);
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
                if !accept_failing {
                    accept_failing = true;
                    note(
                        log,
                        format_args!(
                            "accepting a connection failed: {error}; the daemon tries again"
                        ),
                    );
                }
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
/// says the daemon should stop. A panic here drops `_guard`, and a
/// poisoned state lock sends its reason, and either tells the accept loop
/// to stop.
fn sample(
    shared: &Shared,
    probe: &impl Probe,
    stopped: &mpsc::Receiver<()>,
    log: &Log,
    mut ending: Ending,
) {
    let _guard = ending.sampler_guard();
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
        state.read_at = std::time::Instant::now();
        state.stale_noted = false;
        let replies = state.grant();
        drop(state);
        deliver(shared, replies);
    }
}
