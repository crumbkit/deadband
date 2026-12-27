//! The benchmark of the daemon's overhead. At idle the daemon uses under 1%
//! of one core and under 50 MB of resident memory, and an admission answer
//! takes under 5 ms at p95. The 5 ms limit covers the daemon's answer
//! only; the benchmark prints the client's start-up p95 as reported only
//! and never fails on it. The benchmark measures a release build of the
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
//! A slow machine says nothing about the daemon, so a measure whose
//! attempts all find the echo control slow, before or after, passes and
//! prints `not measured`. The verdict module says when an attempt is
//! quiet; the load average decides nothing.

#![cfg(target_os = "macos")]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]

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
use overhead::verdict::{Attempt, Measure, Verdict, attempts, decide};

/// How long the daemon runs before the benchmark measures it.
const WARM_UP: Duration = Duration::from_secs(5);

/// The window over which the benchmark reads the idle daemon's CPU time.
const IDLE_WINDOW: Duration = Duration::from_secs(30);

/// How long after the timed measures the benchmark reads the daemon's
/// resident memory a last time.
const SETTLE: Duration = Duration::from_secs(5);

/// How long the benchmark waits between one attempt at a measure and the
/// next, so that one brief burst on the machine cannot spoil every attempt.
const SPACING: Duration = Duration::from_secs(5);

#[test]
#[ignore = "the overhead job of the CI workflow runs the benchmark on a release build"]
#[expect(
    clippy::disallowed_macros,
    reason = "BASE-5: the benchmark prints each attempt and verdict to the test output"
)]
fn the_release_daemon_stays_inside_its_overhead_limits_on_a_quiet_machine() {
    let scratch = Scratch::new();
    let daemon = Daemon::start(&scratch);
    let pid = daemon.pid();
    let echo = Echo::start(&scratch.echo());
    let socket = scratch.socket();
    pause(WARM_UP);

    let mut peak = ps::resident(pid);
    let space = || pause(SPACING);
    let idle_cpu = attempts(
        Measure::IdleCpu,
        || idle(&echo, pid, IDLE_WINDOW, &mut peak),
        space,
    );
    let answer = attempts(
        Measure::Answer,
        || timed(&echo, 50, 1_000, |number| ask(&socket, number)),
        space,
    );
    let client = attempts(
        Measure::Startup,
        || timed(&echo, 20, 200, |number| startup(&scratch, number)),
        space,
    );
    pause(SETTLE);
    peak = peak.max(ps::resident(pid));
    let memory = [Attempt {
        load: load_per_core(),
        control_before_us: None,
        control_after_us: None,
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
