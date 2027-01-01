//! Tests of the daemon over real sockets, with a probe whose pressure each
//! test sets.

use std::io::BufReader;
use std::num::NonZeroUsize;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::{
    Log, Settings, Shared, State, Unbound, bind, default_max_jobs, lock, lock_path, serve,
};
use crate::admit::{GIB, Hold, JobId, Threads};
use crate::probe::{Disk, Pressure, Probe, Sample, Unreadable};
use crate::protocol::{Ask, Job, Jobs, Label, Reply, Request, Short, read_line, write_line};
use crate::testing::{TestSocket, socket_path};

mod liveness;
mod private;
mod reply;
mod shown;
mod timeline;

/// Locks the daemon's state `shared`, which no test here has poisoned.
fn held(shared: &Shared) -> std::sync::MutexGuard<'_, State> {
    lock(shared).expect("no test poisons the state lock it locks")
}

/// How long a test waits for a reply that it expects.
const REPLY_WITHIN: Duration = Duration::from_secs(10);

/// How often the test daemon samples its probe.
const SAMPLE_EVERY: Duration = Duration::from_millis(10);

/// How long the test daemon waits for a connection's first line.
const FIRST_LINE_WITHIN: Duration = Duration::from_millis(100);

/// The value of a [`Dial`] that makes its probe fail.
const UNREADABLE: u8 = 3;

/// The cores of the test daemon's machine.
const CORES: usize = 16;

/// A probe whose pressure and free disk the test sets. Its load is 1.
#[derive(Clone)]
struct Dial(Arc<AtomicU8>, Arc<AtomicBool>, Arc<Mutex<()>>);

impl Dial {
    fn new(pressure: Pressure) -> Self {
        let dial = Self(
            Arc::new(AtomicU8::new(0)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(())),
        );
        dial.set(pressure);
        dial
    }

    /// Blocks every sample until the returned guard is dropped.
    fn stall(&self) -> std::sync::MutexGuard<'_, ()> {
        crate::lock::take(&self.2)
    }

    /// Makes the disk's free space critically low, or not.
    fn fill_disk(&self, full: bool) {
        self.1.store(full, Ordering::SeqCst);
    }

    fn set(&self, pressure: Pressure) {
        let value = match pressure {
            Pressure::Normal => 0,
            Pressure::Warn => 1,
            Pressure::Critical => 2,
        };
        self.0.store(value, Ordering::SeqCst);
    }

    fn break_it(&self) {
        self.0.store(UNREADABLE, Ordering::SeqCst);
    }
}

impl Probe for Dial {
    fn sample(&self) -> Result<Sample, Unreadable> {
        drop(crate::lock::take(&self.2));
        let memory_pressure = match self.0.load(Ordering::SeqCst) {
            0 => Pressure::Normal,
            1 => Pressure::Warn,
            2 => Pressure::Critical,
            _ => return Err(Unreadable::Load),
        };
        Ok(Sample {
            load_1m: 1.0,
            memory_pressure,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        })
    }

    fn disk(&self, _path: &Path) -> std::io::Result<Disk> {
        let free = if self.1.load(Ordering::SeqCst) {
            5
        } else {
            500
        };
        Ok(Disk {
            free_bytes: free * GIB,
            total_bytes: 1000 * GIB,
        })
    }
}

/// Starts a daemon with `max_jobs` and `dial` on a new socket, and returns
/// the socket and the daemon's log.
fn start(max_jobs: usize, dial: &Dial) -> (TestSocket, Arc<Mutex<Vec<u8>>>) {
    let path = socket_path();
    let bound = bind(&path).expect("the test socket binds");
    let written = Arc::new(Mutex::new(Vec::new()));
    let log: Log = written.clone();
    let settings = Settings {
        max_jobs: NonZeroUsize::new(max_jobs).expect("the test passes a positive maximum"),
        cores: NonZeroUsize::new(CORES),
        home: Some(std::env::temp_dir()),
        sample_every: SAMPLE_EVERY,
        first_line_within: FIRST_LINE_WITHIN,
    };
    let probe = dial.clone();
    thread::spawn(move || {
        let bound = bound;
        serve(&bound, probe, settings, &log)
    });
    (path, written)
}

/// A client connection that reads replies within [`REPLY_WITHIN`].
struct Client {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Client {
    fn connect(path: &Path) -> Self {
        let stream = UnixStream::connect(path).expect("the daemon accepts");
        stream
            .set_read_timeout(Some(REPLY_WITHIN))
            .expect("the timeout sets");
        let reader = BufReader::new(stream.try_clone().expect("the stream clones"));
        Self { stream, reader }
    }

    fn ask(path: &Path, label: &str) -> Self {
        let mut client = Self::connect(path);
        client.send(&Request::Ask(Ask::blocking(job(label))));
        client
    }

    fn try_ask(path: &Path, label: &str) -> Self {
        let mut client = Self::connect(path);
        client.send(&Request::Ask(Ask::try_only(job(label))));
        client
    }

    fn send(&mut self, request: &Request) {
        write_line(&mut self.stream, request).expect("the request writes");
    }

    fn reply(&mut self) -> Reply {
        read_line(&mut self.reader)
            .expect("the daemon replies in time")
            .expect("the daemon replies before it closes")
    }
}

fn job(label: &str) -> Job {
    Job {
        label: Label::new(label),
        pid: 7,
        command: format!("make {label}"),
        cwd: None,
        workspace: None,
        short: None,
        id: None,
    }
}

/// Returns `job(label)` as the daemon lists it, with the short command that
/// it computes from `make <label>` and the number `id` that its queue gave.
fn shown_job(label: &str, id: u64) -> Job {
    Job {
        short: Some(Short::new("make")),
        id: Some(JobId::new(id)),
        ..job(label)
    }
}

fn jobs(path: &Path) -> Jobs {
    let mut client = Client::connect(path);
    client.send(&Request::Status);
    match client.reply() {
        Reply::Jobs(jobs) => jobs,
        other => panic!("the daemon answered status with {other:?}"),
    }
}

/// The reply to a job that waits behind `ahead` jobs because the most jobs
/// run.
fn queued(ahead: usize, max_jobs: usize) -> Reply {
    Reply::Queued {
        ahead,
        held: Some(Hold::Full { max_jobs }),
    }
}

/// The grant of a job on a daemon of `max_jobs` jobs.
fn granted(max_jobs: usize) -> Reply {
    Reply::Granted {
        threads: Threads::new(CORES / max_jobs),
    }
}

/// Tells the daemon at `path` that the job `label` starts now.
fn start_now_client(path: &Path, label: &str, claimed: usize) -> Client {
    let mut client = Client::connect(path);
    client.send(&Request::Now {
        job: job(label),
        threads: Threads::new(claimed),
    });
    client
}

/// Asks the daemon until `count` jobs run.
fn until_running(path: &Path, count: usize) -> Jobs {
    let begun = std::time::Instant::now();
    loop {
        let listed = jobs(path);
        if listed.running.len() == count {
            return listed;
        }
        assert!(begun.elapsed() < REPLY_WITHIN, "{listed:?}");
    }
}

#[test]
fn a_now_job_shows_in_status_and_a_new_job_waits_behind_it() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let _running = start_now_client(&path, "a", 16);
    let listed = until_running(&path, 1);
    assert_eq!(listed.running, [shown_job("a", 0)]);
    assert_eq!(Client::ask(&path, "b").reply(), queued(0, 1));
}

#[test]
fn a_now_job_that_closes_its_connection_frees_its_place() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let running = start_now_client(&path, "a", 16);
    until_running(&path, 1);
    let mut waiting = Client::ask(&path, "b");
    assert_eq!(waiting.reply(), queued(0, 1));
    drop(running);
    assert_eq!(waiting.reply(), granted(1));
}

#[test]
fn a_now_job_that_says_it_ended_frees_its_place() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut running = start_now_client(&path, "a", 16);
    until_running(&path, 1);
    let mut waiting = Client::ask(&path, "b");
    assert_eq!(waiting.reply(), queued(0, 1));
    running.send(&Request::Done {
        exit_code: Some(0),
        signal: None,
    });
    assert_eq!(waiting.reply(), granted(1));
}

#[test]
fn a_now_job_that_claims_huge_threads_counts_as_one_grant() {
    let (path, _) = start(2, &Dial::new(Pressure::Normal));
    let _running = start_now_client(&path, "a", usize::MAX);
    until_running(&path, 1);
    assert_eq!(Client::ask(&path, "b").reply(), granted(2));
}

#[test]
fn a_job_starts_at_once_when_nothing_runs() {
    let (path, _) = start(1, &Dial::new(Pressure::Critical));
    assert_eq!(Client::ask(&path, "a").reply(), granted(1));
}

#[test]
fn a_second_job_waits_until_the_first_job_says_it_ended() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(1));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), queued(0, 1));
    first.send(&Request::Done {
        exit_code: Some(0),
        signal: None,
    });
    assert_eq!(second.reply(), granted(1));
}

#[test]
fn a_waiting_job_starts_when_the_client_of_the_running_job_disconnects() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(1));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), queued(0, 1));
    drop(first);
    assert_eq!(second.reply(), granted(1));
}

#[test]
fn status_lists_the_running_and_the_waiting_jobs() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(1));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), queued(0, 1));
    assert_eq!(
        jobs(&path),
        Jobs {
            max_jobs: 1,
            running: vec![shown_job("a", 0)],
            waiting: vec![shown_job("b", 1)],
            held: Some(Hold::Full { max_jobs: 1 }),
        }
    );
}

#[test]
fn a_job_waits_under_warn_pressure_and_starts_when_pressure_falls_to_normal() {
    let dial = Dial::new(Pressure::Warn);
    let (path, _) = start(2, &dial);
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(2));
    let mut second = Client::ask(&path, "b");
    let held = Some(Hold::Memory {
        pressure: Pressure::Warn,
    });
    assert_eq!(second.reply(), Reply::Queued { ahead: 0, held });
    dial.set(Pressure::Normal);
    assert_eq!(second.reply(), granted(2));
}

#[test]
fn status_reports_the_hold_that_follows_the_machine_and_none_once_the_queue_drains() {
    let dial = Dial::new(Pressure::Warn);
    let (path, _) = start(2, &dial);
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(2));
    let mut second = Client::ask(&path, "b");
    let memory = Hold::Memory {
        pressure: Pressure::Warn,
    };
    assert_eq!(
        second.reply(),
        Reply::Queued {
            ahead: 0,
            held: Some(memory),
        }
    );
    assert_eq!(jobs(&path).held, Some(memory));
    dial.set(Pressure::Normal);
    assert_eq!(second.reply(), granted(2));
    let mut third = Client::ask(&path, "c");
    assert_eq!(third.reply(), queued(0, 2));
    assert_eq!(jobs(&path).held, Some(Hold::Full { max_jobs: 2 }));
    first.send(&Request::Done {
        exit_code: Some(0),
        signal: None,
    });
    assert_eq!(third.reply(), granted(2));
    let drained = jobs(&path);
    assert_eq!(drained.held, None);
    assert!(drained.waiting.is_empty(), "{drained:?}");
}

#[test]
fn a_job_waits_while_free_disk_is_critically_low_even_when_nothing_runs_and_starts_when_freed() {
    let dial = Dial::new(Pressure::Normal);
    dial.fill_disk(true);
    let (path, _) = start(2, &dial);
    let mut first = Client::ask(&path, "a");
    assert!(
        matches!(
            first.reply(),
            Reply::Queued {
                ahead: 0,
                held: Some(Hold::Disk { .. }),
            }
        ),
        "the low disk holds the first job"
    );
    dial.fill_disk(false);
    assert_eq!(first.reply(), granted(2));
}

#[test]
fn a_second_job_starts_at_once_while_free_disk_is_ample() {
    let (path, _) = start(2, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(2));
    assert_eq!(Client::ask(&path, "b").reply(), granted(2));
}

#[test]
fn jobs_start_while_places_are_free_when_the_probe_fails_and_the_log_says_why() {
    let dial = Dial::new(Pressure::Normal);
    dial.break_it();
    let (path, log) = start(2, &dial);
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(2));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), granted(2));
    let mut third = Client::ask(&path, "c");
    assert_eq!(third.reply(), queued(0, 2));
    let log = String::from_utf8(crate::lock::take(&log).clone()).expect("UTF-8");
    assert_eq!(
        log,
        "deadband: deadband could not read the 1-minute load average, so each job starts once a place is free until it reads again\n"
    );
}

#[test]
fn bind_refuses_a_socket_that_a_daemon_answers_on() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    assert!(matches!(bind(&path), Err(Unbound::Running { .. })));
}

#[test]
fn bind_replaces_a_socket_file_that_no_daemon_answers_on() {
    let path = socket_path();
    drop(UnixListener::bind(&path).expect("the stale socket binds"));
    assert!(path.exists());
    let bound = bind(&path).expect("bind replaces the stale socket");
    drop(bound);
}

#[test]
fn bind_refuses_a_path_that_is_not_a_socket_and_leaves_it_in_place() {
    let path = socket_path();
    std::fs::create_dir(&*path).expect("the test directory is made");
    assert!(matches!(bind(&path), Err(Unbound::NotSocket { .. })));
    assert!(path.is_dir());
    std::fs::remove_dir(&*path).expect("the test directory is removed");
}

#[test]
fn bind_refuses_while_another_daemon_holds_the_lock_even_without_its_socket() {
    let path = socket_path();
    let first = bind(&path).expect("the first daemon binds");
    std::fs::remove_file(&*path).expect("the socket file is removed");
    assert!(matches!(bind(&path), Err(Unbound::Running { .. })));
    drop(first);
    assert!(lock_path(&path).exists());
    bind(&path).expect("a daemon binds once the lock is free");
}

#[test]
fn the_socket_and_its_lock_file_are_open_to_their_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let path = socket_path();
    let _bound = bind(&path).expect("the test socket binds");
    for file in [path.to_path_buf(), lock_path(&path)] {
        let mode = std::fs::metadata(&file)
            .expect("the file exists")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{} has mode {mode:o}", file.display());
    }
}

#[test]
fn a_waiting_client_that_disconnects_leaves_the_queue_and_the_next_moves_up() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(1));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), queued(0, 1));
    let mut third = Client::ask(&path, "c");
    assert_eq!(third.reply(), queued(1, 1));
    drop(second);
    let mut listed = jobs(&path);
    while listed.waiting.len() > 1 {
        listed = jobs(&path);
    }
    assert_eq!(listed.waiting, vec![shown_job("c", 2)]);
    first.send(&Request::Done {
        exit_code: Some(0),
        signal: None,
    });
    assert_eq!(third.reply(), granted(1));
}

#[test]
fn a_line_the_daemon_cannot_read_after_an_ask_removes_that_job() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut first = Client::ask(&path, "a");
    assert_eq!(first.reply(), granted(1));
    let mut second = Client::ask(&path, "b");
    assert_eq!(second.reply(), queued(0, 1));
    std::io::Write::write_all(&mut first.stream, b"not json\n").expect("the line writes");
    assert_eq!(second.reply(), granted(1));
}

#[test]
fn a_client_that_sends_nothing_is_closed_and_does_not_hold_up_others() {
    let (path, _) = start(1, &Dial::new(Pressure::Normal));
    let mut silent = Client::connect(&path);
    assert_eq!(Client::ask(&path, "a").reply(), granted(1));
    let closed: Option<Reply> = read_line(&mut silent.reader).expect("the daemon closes it");
    assert_eq!(closed, None);
}

#[test]
fn the_default_maximum_is_a_quarter_of_the_cores_rounded_up_and_at_least_one() {
    assert_eq!(default_max_jobs(NonZeroUsize::new(14)).get(), 4);
    assert_eq!(default_max_jobs(NonZeroUsize::new(16)).get(), 4);
    assert_eq!(default_max_jobs(NonZeroUsize::new(10)).get(), 3);
    assert_eq!(default_max_jobs(NonZeroUsize::new(1)).get(), 1);
    assert_eq!(default_max_jobs(None).get(), 1);
}

#[test]
fn a_path_that_is_not_a_socket_is_named_in_the_fields_and_the_hint_says_the_repair() {
    use crumbkit::{Failure, FieldValue, Recovery};

    let path = socket_path();
    std::fs::create_dir(&*path).expect("the test directory is made");
    let failure = bind(&path).expect_err("a directory is not a socket");
    std::fs::remove_dir(&*path).expect("the test directory is removed");
    let fields = failure.fields();
    assert_eq!(fields.len(), 1, "{fields:?}");
    assert_eq!(fields[0].name(), "path");
    let shown = path.to_str().expect("the test path is UTF-8");
    assert_eq!(fields[0].value(), &FieldValue::from(shown));
    assert!(
        matches!(failure.recovery(), Recovery::Hint(ref text) if text.contains("DEADBAND_SOCKET")),
        "{:?}",
        failure.recovery()
    );
}

#[test]
fn a_running_daemon_names_its_path_and_offers_no_next_step() {
    use crumbkit::{Failure, Recovery};

    let path = socket_path();
    let first = bind(&path).expect("the first daemon binds");
    let failure = bind(&path).expect_err("the second daemon is refused");
    drop(first);
    assert_eq!(failure.fields().len(), 1);
    assert!(matches!(failure.recovery(), Recovery::None { .. }));
}

/// A probe that reads once and panics at every later sample.
#[derive(Clone)]
struct PanicsAfterOne(Arc<AtomicUsize>);

impl Probe for PanicsAfterOne {
    fn sample(&self) -> Result<Sample, Unreadable> {
        assert!(
            self.0.fetch_add(1, Ordering::SeqCst) == 0,
            "the test probe panics at its second sample"
        );
        Ok(Sample {
            load_1m: 1.0,
            memory_pressure: Pressure::Normal,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        })
    }

    fn disk(&self, _path: &Path) -> std::io::Result<Disk> {
        Err(std::io::Error::other("the test probe reads no disk"))
    }
}

#[test]
fn a_daemon_stops_serving_when_its_socket_file_is_removed() {
    let path = socket_path();
    let bound = bind(&path).expect("the test socket binds");
    let settings = Settings {
        sample_every: SAMPLE_EVERY,
        ..Settings::new(
            NonZeroUsize::new(2).expect("two is positive"),
            NonZeroUsize::new(CORES),
            None,
        )
    };
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let (ended, ends) = mpsc::channel();
    thread::spawn(move || {
        let bound = bound;
        let _ = ended.send(serve(&bound, Dial::new(Pressure::Normal), settings, &log));
    });
    let _ = jobs(&path);
    std::fs::remove_file(&*path).expect("the socket file is removed");
    let error = ends
        .recv_timeout(REPLY_WITHIN)
        .expect("the daemon stops serving");
    assert!(error.to_string().contains("socket"), "{error}");
}

#[test]
fn a_daemon_stops_serving_when_its_sampler_panics() {
    let path = socket_path();
    let bound = bind(&path).expect("the test socket binds");
    let settings = Settings {
        sample_every: SAMPLE_EVERY,
        ..Settings::new(
            NonZeroUsize::new(2).expect("two is positive"),
            NonZeroUsize::new(CORES),
            None,
        )
    };
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let (ended, ends) = mpsc::channel();
    thread::spawn(move || {
        let bound = bound;
        let _ = ended.send(serve(
            &bound,
            PanicsAfterOne(Arc::new(AtomicUsize::new(0))),
            settings,
            &log,
        ));
    });
    let error = ends
        .recv_timeout(REPLY_WITHIN)
        .expect("the daemon stops serving");
    assert!(error.to_string().contains("sampler"), "{error}");
}

#[test]
fn a_try_ask_grants_when_room_allows_and_returns_busy_without_queueing_when_full() {
    let dial = Dial::new(Pressure::Normal);
    let (path, _) = start(1, &dial);
    let mut first = Client::try_ask(&path, "first");
    assert_eq!(first.reply(), granted(1));

    let mut second = Client::try_ask(&path, "second");
    assert_eq!(
        second.reply(),
        Reply::Busy {
            held: Hold::Full { max_jobs: 1 }
        }
    );
    let listed = jobs(&path);
    assert_eq!(listed.running.len(), 1);
    assert!(listed.waiting.is_empty());
    assert_eq!(listed.held, None);
}

#[test]
fn a_try_ask_does_not_cut_ahead_of_a_waiting_job() {
    let dial = Dial::new(Pressure::Warn);
    let (path, _) = start(2, &dial);
    let mut first = Client::ask(&path, "first");
    assert_eq!(first.reply(), granted(2));
    let mut waiting = Client::ask(&path, "waiting");
    assert!(matches!(waiting.reply(), Reply::Queued { ahead: 0, .. }));

    let mut trying = Client::try_ask(&path, "trying");
    assert_eq!(
        trying.reply(),
        Reply::Busy {
            held: Hold::Memory {
                pressure: Pressure::Warn
            }
        }
    );
    let listed = jobs(&path);
    assert_eq!(listed.running.len(), 1);
    assert_eq!(listed.waiting.len(), 1);
    assert_eq!(listed.waiting[0].label.as_str(), "waiting");
}
