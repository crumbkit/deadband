//! The benchmark of the daemon's overhead. At idle the daemon uses under 1%
//! of one core and under 50 MB of resident memory, and an admission answer
//! takes under 5 ms at p95. The benchmark measures a release build of the
//! daemon on macOS, where the probe reads the machine, and the `overhead`
//! job of the CI workflow runs it on a runner with nothing else running:
//!
//! ```sh
//! cargo nextest run --locked --cargo-profile release --run-ignored only --test overhead --no-capture
//! ```
//!
//! Its test is ignored, so the pull-request lane does not run it. The unit
//! tests of its verdict and of its `ps` reader run in every lane on macOS.
//!
//! A loaded machine says nothing about the daemon, so a measure whose
//! attempts all start or end with a 1-minute load above one per logical
//! core, or whose control is slow, passes and prints `not measured`. The
//! verdict module says when an attempt is quiet.

#![cfg(target_os = "macos")]

// The helpers sit in a test-only module, so clippy treats them as test code,
// as the helpers of tests/run.rs do.
#[cfg(test)]
mod overhead {
    pub(crate) mod daemon;
    pub(crate) mod measure;
    pub(crate) mod ps;
    pub(crate) mod verdict;
}

use std::time::Duration;

use overhead::daemon::{Daemon, Scratch};
use overhead::measure::{Echo, ask, idle, load_per_core, pause, startup, timed};
use overhead::ps;
use overhead::verdict::{Attempt, Measure, Verdict, decide};

/// The attempts each load-dependent measure gets. The first quiet one
/// decides it.
const ATTEMPTS: usize = 3;

/// How long the daemon runs before the benchmark measures it.
const WARM_UP: Duration = Duration::from_secs(5);

/// The window over which the benchmark reads the idle daemon's CPU time.
const IDLE_WINDOW: Duration = Duration::from_secs(30);

/// How long after the timed measures the benchmark reads the daemon's
/// resident memory a last time.
const SETTLE: Duration = Duration::from_secs(5);

/// Takes up to [`ATTEMPTS`] attempts at `measure` with `attempt`, stops at
/// the first quiet one, and returns them in the order they ran.
fn attempts(measure: Measure, mut attempt: impl FnMut() -> Attempt) -> Vec<Attempt> {
    let mut taken = Vec::with_capacity(ATTEMPTS);
    for _ in 0..ATTEMPTS {
        let next = attempt();
        taken.push(next);
        if measure.is_quiet(&next) {
            break;
        }
    }
    taken
}

#[test]
#[ignore = "the overhead job of the CI workflow runs the benchmark on a release build"]
fn the_release_daemon_stays_inside_its_overhead_limits_on_a_quiet_machine() {
    let scratch = Scratch::new();
    let daemon = Daemon::start(&scratch);
    let pid = daemon.pid();
    let echo = Echo::start(&scratch.echo());
    let socket = scratch.socket();
    pause(WARM_UP);

    let mut peak = ps::resident(pid);
    let idle_cpu = attempts(Measure::IdleCpu, || idle(pid, IDLE_WINDOW, &mut peak));
    let answer = attempts(Measure::Answer, || {
        timed(&echo, 50, 1_000, |number| ask(&socket, number))
    });
    let client = attempts(Measure::Startup, || {
        timed(&echo, 20, 200, |number| startup(&scratch, number))
    });
    pause(SETTLE);
    peak = peak.max(ps::resident(pid));
    let load = load_per_core();
    let memory = [Attempt {
        load_start: load,
        load_end: load,
        control_p95_us: None,
        value: Some(peak),
    }];

    let verdicts: Vec<(Measure, Verdict)> = [
        (Measure::IdleCpu, &idle_cpu[..]),
        (Measure::Memory, &memory[..]),
        (Measure::Answer, &answer[..]),
        (Measure::Startup, &client[..]),
    ]
    .into_iter()
    .map(|(measure, taken)| {
        for (attempt, number) in taken.iter().zip(1..) {
            println!("{measure:?} attempt {number}: {attempt:?}");
        }
        (measure, decide(measure, taken))
    })
    .collect();
    for (measure, verdict) in &verdicts {
        println!("{}", measure.line(verdict));
    }
    let over: Vec<String> = verdicts
        .iter()
        .filter(|(_, verdict)| !verdict.passes())
        .map(|(measure, verdict)| measure.line(verdict))
        .collect();
    assert!(
        over.is_empty(),
        "the daemon is over its overhead limits: {over:?}; its log: {:?}",
        daemon.logged()
    );
}
