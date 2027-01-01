//! Tests of daemon liveness: stopping when the socket or lock file is
//! removed or replaced, when the sampler panics, or when the operating
//! system refuses a thread, and admitting waiting jobs when the sampler
//! stalls and its last reading goes stale.

use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use super::super::{Log, Settings, bind, serve};
use super::{CORES, Client, Dial, REPLY_WITHIN, SAMPLE_EVERY, granted, jobs, start};
use crate::admit::Hold;
use crate::probe::{Disk, Pressure, Probe, Sample, Unreadable};
use crate::testing::{TestSocket, socket_path};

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

    fn disk(&self, _path: &Path) -> io::Result<Disk> {
        Err(io::Error::other("the test probe reads no disk"))
    }
}

/// Starts a daemon on a new socket with `probe`, and returns the socket and
/// a channel that receives the error `serve` returns.
fn serving(probe: impl Probe + Clone + Send + 'static) -> (TestSocket, Receiver<io::Error>) {
    let path = socket_path();
    let ends = serving_refusing(&path, probe, None);
    (path, ends)
}

/// Starts a daemon on `path`, optionally refusing threads named `refused`.
fn serving_refusing(
    path: &Path,
    probe: impl Probe + Clone + Send + 'static,
    refused: Option<&'static str>,
) -> Receiver<io::Error> {
    serving_logged(path, probe, refused, Arc::new(Mutex::new(Vec::new())))
}

/// Starts a daemon on `path` writing its log to `log`.
fn serving_logged(
    path: &Path,
    probe: impl Probe + Clone + Send + 'static,
    refused: Option<&'static str>,
    log: Log,
) -> Receiver<io::Error> {
    let bound = bind(path).expect("the test socket binds");
    let settings = Settings {
        sample_every: SAMPLE_EVERY,
        ..Settings::new(
            NonZeroUsize::new(2).expect("two is positive"),
            NonZeroUsize::new(CORES),
            None,
        )
    };
    let (ended_tx, ends) = mpsc::channel();
    thread::spawn(move || {
        if let Some(name) = refused {
            crate::spawn::refuse(name);
        }
        let error = serve(&bound, probe, settings, &log);
        crate::spawn::allow();
        let _ = ended_tx.send(error);
    });
    ends
}

/// Returns the error that `serve` returned, or fails when it keeps serving.
fn ended(ends: &Receiver<io::Error>) -> io::Error {
    ends.recv_timeout(REPLY_WITHIN)
        .expect("the daemon stops serving")
}

#[test]
fn a_daemon_stops_serving_when_its_socket_file_is_removed() {
    let (path, ends) = serving(Dial::new(Pressure::Normal));
    let _ = jobs(&path);
    std::fs::remove_file(&*path).expect("the socket file is removed");
    assert!(ended(&ends).to_string().contains("socket"));
}

#[test]
fn a_daemon_stops_serving_when_another_socket_replaces_its_file() {
    let (path, ends) = serving(Dial::new(Pressure::Normal));
    let _ = jobs(&path);
    std::fs::remove_file(&*path).expect("the socket file is removed");
    let _other = UnixListener::bind(&*path).expect("another socket takes the path");
    assert!(ended(&ends).to_string().contains("socket"));
}

#[test]
fn a_daemon_whose_sampler_is_stalled_stops_serving_when_its_socket_file_is_removed() {
    let dial = Dial::new(Pressure::Normal);
    let (path, ends) = serving(dial.clone());
    let _ = jobs(&path);
    let _stalled = dial.stall();
    std::fs::remove_file(&*path).expect("the socket file is removed");
    assert!(ended(&ends).to_string().contains("socket"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_daemon_stops_serving_when_its_lock_file_is_removed() {
    let (path, ends) = serving(Dial::new(Pressure::Normal));
    let _ = jobs(&path);
    std::fs::remove_file(super::super::lock_path(&path)).expect("the lock file is removed");
    assert!(ended(&ends).to_string().contains("lock file"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_daemon_stops_serving_when_another_file_replaces_its_lock_file() {
    let (path, ends) = serving(Dial::new(Pressure::Normal));
    let _ = jobs(&path);
    let lock = super::super::lock_path(&path);
    std::fs::remove_file(&lock).expect("the lock file is removed");
    let _other = UnixListener::bind(&lock).expect("another file takes the path");
    assert!(ended(&ends).to_string().contains("lock file"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_daemon_whose_lock_file_is_replaced_before_it_serves_stops_serving() {
    let path = socket_path();
    let bound = bind(&path).expect("the test socket binds");
    let lock = super::super::lock_path(&path);
    std::fs::remove_file(&lock).expect("the lock file is removed");
    let _other = UnixListener::bind(&lock).expect("another file takes the path");
    let settings = Settings {
        sample_every: SAMPLE_EVERY,
        ..Settings::new(
            NonZeroUsize::new(2).expect("two is positive"),
            NonZeroUsize::new(CORES),
            None,
        )
    };
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let (ended_tx, ends) = mpsc::channel();
    thread::spawn(move || {
        let _ = ended_tx.send(serve(&bound, Dial::new(Pressure::Normal), settings, &log));
    });
    assert!(ended(&ends).to_string().contains("lock file"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_daemon_whose_lock_file_is_untouched_keeps_serving() {
    let (path, ends) = serving(Dial::new(Pressure::Normal));
    let _ = jobs(&path);
    assert!(
        ends.recv_timeout(std::time::Duration::from_millis(1500))
            .is_err(),
        "the daemon passed several checks"
    );
    let _ = jobs(&path);
}

#[test]
fn a_daemon_that_cannot_start_a_connections_thread_stops_serving_and_closes_it() {
    use std::io::Read as _;

    let path = socket_path();
    let ends = serving_refusing(
        &path,
        Dial::new(Pressure::Normal),
        Some("deadband-connection"),
    );
    let mut stream = std::os::unix::net::UnixStream::connect(&*path).expect("the client connects");
    stream
        .set_read_timeout(Some(REPLY_WITHIN))
        .expect("the timeout is set");
    let error = ended(&ends).to_string();
    assert!(error.contains("thread"), "{error}");
    let mut rest = Vec::new();
    assert_eq!(
        stream.read_to_end(&mut rest).expect("the daemon closes it"),
        0
    );
}

#[test]
fn a_daemon_that_cannot_start_its_sampler_stops_serving() {
    let path = socket_path();
    let ends = serving_refusing(&path, Dial::new(Pressure::Normal), Some("deadband-sampler"));
    let error = ended(&ends).to_string();
    assert!(error.contains("sampler"), "{error}");
}

#[test]
fn a_daemon_that_cannot_start_its_watchdog_stops_serving() {
    let path = socket_path();
    let ends = serving_refusing(&path, Dial::new(Pressure::Normal), Some("deadband-age"));
    let error = ended(&ends).to_string();
    assert!(error.contains("watchdog"), "{error}");
}

#[test]
fn a_daemon_stops_serving_when_its_sampler_panics() {
    let (_path, ends) = serving(PanicsAfterOne(Arc::new(AtomicUsize::new(0))));
    assert!(ended(&ends).to_string().contains("sampler"));
}

#[test]
fn a_job_starts_when_the_sampler_stalls_and_its_last_reading_holds_the_job() {
    let dial = Dial::new(Pressure::Normal);
    dial.fill_disk(true);
    let (path, _) = start(2, &dial);
    let mut first = Client::ask(&path, "a");
    assert!(
        matches!(
            first.reply(),
            crate::protocol::Reply::Queued {
                held: Some(Hold::Disk { .. }),
                ..
            }
        ),
        "the low disk holds the job while the sampler reads"
    );
    let _stalled = dial.stall();
    assert_eq!(first.reply(), granted(2));
}

#[derive(Default)]
struct GateState {
    closed: bool,
    waiting: usize,
}

/// A gate that holds every write to a [`Gated`] log while it is closed.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<GateState>, Condvar)>);

impl Gate {
    fn set(&self, closed: bool) {
        let (state, changed) = &*self.0;
        state.lock().expect("gate lock").closed = closed;
        changed.notify_all();
    }

    fn holds_a_write(&self, within: Duration) -> bool {
        let (state, changed) = &*self.0;
        let state = state.lock().expect("gate lock");
        let (state, _) = changed
            .wait_timeout_while(state, within, |state| state.waiting == 0)
            .expect("gate condvar");
        state.waiting > 0
    }
}

/// A log whose writes wait while its [`Gate`] is closed.
struct Gated(Gate);

impl Write for Gated {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (state, changed) = &*self.0.0;
        let mut state = state.lock().expect("gate lock");
        state.waiting += 1;
        changed.notify_all();
        while state.closed {
            state = changed.wait(state).expect("gate condvar");
        }
        state.waiting -= 1;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn status_and_grants_complete_while_stale_log_is_blocked() {
    let dial = Dial::new(Pressure::Normal);
    let gate = Gate::default();
    let path = socket_path();
    let log: Log = Arc::new(Mutex::new(Gated(gate.clone())));
    let _ends = serving_logged(&path, dial.clone(), None, log);
    let _ = jobs(&path);
    gate.set(true);
    let stalled = dial.stall();
    assert!(
        gate.holds_a_write(REPLY_WITHIN),
        "the watchdog writes that the reading is stale"
    );
    assert!(jobs(&path).waiting.is_empty());
    assert_eq!(Client::ask(&path, "a").reply(), granted(2));
    gate.set(false);
    drop(stalled);
}
