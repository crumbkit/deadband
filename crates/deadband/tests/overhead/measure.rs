//! Takes the attempts of each measure: the control before and after, the
//! load, and the samples.

#![expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the benchmark reads the clock to time the daemon and its control"
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

use deadband::admit::Lane;
use deadband::probe::{Probe, System};
use deadband::protocol::{Job, Label, Reply, Request, read_line, write_line};

use super::daemon::Scratch;
use super::ps;
use super::verdict::{Attempt, p95};

/// How long an answer or an echo has to arrive before the benchmark fails.
const REPLY_WITHIN: Duration = Duration::from_secs(10);

/// The round trips of the control in each timed attempt.
const CONTROL_TRIPS: usize = 1_000;

/// Waits for `duration`.
pub(crate) fn pause(duration: Duration) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the benchmark measures the daemon over a fixed window of wall time"
    )]
    std::thread::sleep(duration);
}

/// Returns `duration` in whole microseconds.
fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// Returns the 1-minute load average divided by the logical cores.
///
/// # Panics
///
/// Panics when the probe cannot read the load or the cores.
pub(crate) fn load_per_core() -> f64 {
    let sample = System
        .sample()
        .unwrap_or_else(|error| panic!("the load cannot be read: {error}"));
    let cores = std::thread::available_parallelism()
        .unwrap_or_else(|error| panic!("the cores cannot be read: {error}"));
    let cores = u32::try_from(cores.get()).unwrap_or(u32::MAX);
    sample.load_1m / f64::from(cores)
}

/// Measures the daemon `pid`'s CPU share over `window`, in parts per
/// million of one core, reading its resident memory once a second into
/// `peak`. It takes the `echo` control just before and just after the
/// window.
pub(crate) fn idle(echo: &Echo, pid: u32, window: Duration, peak: &mut u64) -> Attempt {
    let load = load_per_core();
    let control_before_us = echo.p95();
    let before = ps::cpu_time(pid);
    let started = Instant::now();
    while started.elapsed() < window {
        pause(Duration::from_secs(1));
        *peak = (*peak).max(ps::resident(pid));
    }
    let used = ps::cpu_time(pid).saturating_sub(before);
    let wall = micros(started.elapsed()).max(1);
    Attempt {
        load,
        control_before_us: Some(control_before_us),
        control_after_us: Some(echo.p95()),
        value: Some(used.saturating_mul(1_000_000) / wall),
    }
}

/// Takes one timed attempt: the `echo` control, `warm` untimed samples of
/// `sample`, then `count` timed ones, whose p95 is the value, and the
/// control again.
pub(crate) fn timed(
    echo: &Echo,
    warm: usize,
    count: usize,
    mut sample: impl FnMut(usize) -> u64,
) -> Attempt {
    let load = load_per_core();
    let control_before_us = echo.p95();
    for number in 0..warm {
        sample(number);
    }
    let mut samples: Vec<u64> = (0..count).map(&mut sample).collect();
    Attempt {
        load,
        control_before_us: Some(control_before_us),
        control_after_us: Some(echo.p95()),
        value: p95(&mut samples),
    }
}

/// Asks the daemon on `socket` for a job as `deadband run` does, on a new
/// connection, and returns the microseconds from before the connection to
/// after the first reply. On a grant it says the job is done.
///
/// # Panics
///
/// Panics, naming request `number`, when the connection or the reply
/// fails.
pub(crate) fn ask(socket: &Path, number: usize) -> u64 {
    let job = Job {
        label: Label::new("overhead"),
        pid: std::process::id(),
        command: "/usr/bin/true".to_owned(),
        lane: Lane::Normal,
        watched: false,
        cwd: None,
        workspace: None,
        short: None,
        id: None,
        beats: false,
    };
    let fail = |what: &str| -> ! { panic!("request {number} failed: {what}") };
    let started = Instant::now();
    let stream = UnixStream::connect(socket).unwrap_or_else(|error| fail(&error.to_string()));
    stream
        .set_read_timeout(Some(REPLY_WITHIN))
        .unwrap_or_else(|error| fail(&error.to_string()));
    write_line(&mut &stream, &Request::Ask(job)).unwrap_or_else(|error| fail(&error.to_string()));
    let mut reader = BufReader::new(&stream);
    let reply: Reply = read_line(&mut reader)
        .unwrap_or_else(|error| fail(&error.to_string()))
        .unwrap_or_else(|| fail("the daemon closed the connection before it answered"));
    let took = micros(started.elapsed());
    if matches!(reply, Reply::Granted { .. }) {
        let done = Request::Done {
            exit_code: Some(0),
            signal: None,
            usage: None,
        };
        write_line(&mut &stream, &done).unwrap_or_else(|error| fail(&error.to_string()));
    }
    took
}

/// Runs `deadband run --label overhead -- /usr/bin/true` and
/// `/usr/bin/true` directly, in the order `number` chooses, and returns
/// the microseconds the first took beyond the second, or 0 when it took
/// less.
///
/// # Panics
///
/// Panics when either command does not run or does not succeed.
pub(crate) fn startup(scratch: &Scratch, number: usize) -> u64 {
    let deadband = Path::new(env!("CARGO_BIN_EXE_deadband"));
    let truth = Path::new("/usr/bin/true");
    let run = || {
        time(
            scratch,
            deadband,
            &["run", "--label", "overhead", "--", "/usr/bin/true"],
        )
    };
    let direct = || time(scratch, truth, &[]);
    let (through, alone) = if number.is_multiple_of(2) {
        let through = run();
        (through, direct())
    } else {
        let alone = direct();
        (run(), alone)
    };
    through.saturating_sub(alone)
}

/// Runs `program` with `args` and returns the microseconds from its spawn
/// to its exit.
fn time(scratch: &Scratch, program: &Path, args: &[&str]) -> u64 {
    let mut command = scratch.command(program, args);
    let started = Instant::now();
    #[expect(
        clippy::disallowed_methods,
        reason = "the benchmark times the built binary, as a person would run it"
    )]
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("{} did not run: {error}", program.display()));
    let took = micros(started.elapsed());
    assert!(
        status.success(),
        "{} {args:?} failed: {status}",
        program.display()
    );
    took
}

/// A listener in the benchmark's own process that echoes one line on each
/// connection. Its round trips show how fast the machine answers a socket
/// when no deadband code runs.
#[derive(Debug)]
pub(crate) struct Echo {
    /// The listener's socket.
    socket: std::path::PathBuf,
}

impl Echo {
    /// Listens on `socket` on a thread that lives until the benchmark's
    /// process ends.
    pub(crate) fn start(socket: &Path) -> Self {
        let listener = UnixListener::bind(socket)
            .unwrap_or_else(|error| panic!("the control cannot listen: {error}"));
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_ok() {
                    let _ = (&stream).write_all(line.as_bytes());
                }
            }
        });
        Self {
            socket: socket.to_owned(),
        }
    }

    /// Returns the p95, in microseconds, of [`CONTROL_TRIPS`] round trips,
    /// each on a new connection.
    fn p95(&self) -> u64 {
        let mut trips: Vec<u64> = (0..CONTROL_TRIPS).map(|number| self.trip(number)).collect();
        p95(&mut trips).unwrap_or(u64::MAX)
    }

    /// Makes one round trip and returns its microseconds.
    fn trip(&self, number: usize) -> u64 {
        let fail = |error: std::io::Error| -> ! { panic!("control trip {number} failed: {error}") };
        let started = Instant::now();
        let stream = UnixStream::connect(&self.socket).unwrap_or_else(|error| fail(error));
        stream
            .set_read_timeout(Some(REPLY_WITHIN))
            .unwrap_or_else(|error| fail(error));
        (&stream)
            .write_all(b"ping\n")
            .unwrap_or_else(|error| fail(error));
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .unwrap_or_else(|error| fail(error));
        assert_eq!(line, "ping\n", "control trip {number} echoed {line:?}");
        micros(started.elapsed())
    }
}
