# Architecture

deadband keeps a busy machine usable while many heavy jobs, such as cargo
builds and test runs, compete for it.

## Overview

deadband is one binary with a small per-user daemon. A job asks the daemon
for admission over a Unix socket before it starts. If the daemon is not
running or closes the connection, the job fails open and runs at once.

The daemon owns the FIFO queue of waiting jobs and the list of running ones.
It samples the machine once a second and grants waiting jobs as the
admission rule allows. The client asks for admission, waits on the socket,
starts the job with parallelism variables set for the job, keeps the Unix
socket open while the job runs (EOF = job finished), and reports the job's
exit status.

```text
          deadband run --label cargo-test -- cargo nextest run
                               |
                               v
 +--------------+  ask/grant  +-----------------------------+
 | client (cli) |------------>| daemon                      |
 +--------------+ Unix socket |                             |
        |                     |  probe --> admit (FIFO)     |
        | starts the job      +-----------------------------+
        v
   job process
```

## Modules

| Module | Owns |
| --- | --- |
| probe | Reads CPU load, memory pressure, swap and disk space from macOS every second behind a trait. `probe/macos.rs` is the only module with `unsafe` code (`getloadavg`, `sysctlbyname`, `confstr`, `getpeereid`, `sigaction`). |
| admit | Pure admission rule (`admits`) and FIFO `Queue`. Holds jobs on `max_jobs` even when the probe fails, and on critically low disk even when nothing runs; otherwise admits when nothing runs or the probe fails, and holds on memory pressure or projected load. |
| admission | Public library seam (`admit`, `start_now`, `Asked`, `Admitted`) used by `deadband run` and embedding programs. |
| daemon | Listens on the Unix socket, samples the probe once a second, watches for stalled readings (treating readings older than 5 sample intervals as a failed probe), grants waiting jobs under one lock, writes replies with the lock released, checks socket and lock file liveness every 60 samples, and remembers the last 64 ended jobs in memory for `deadband top`. |
| serve | One public call, `run_daemon`, that binds the socket and runs the daemon. |
| client | Connects to the daemon (verifying directory safety and peer uid), exchanges `Ask`/`Now`/`Status`/`Timeline` lines with a 2-second first-reply deadline, and holds the open `Lease` socket connection while the job runs. |
| protocol | One-line JSON messages over the Unix socket (`Request`, `Reply`, `Job`, `Jobs`, `Timeline`). |
| name | Workspace discovery from `.deadband-workspace`, short-command extraction, and job display formatting for `status` and `top`. |
| socket | Resolves the Unix socket path from the environment and macOS per-user temporary directory. |
| spawn | Starts daemon threads and returns OS thread refusals as errors instead of panicking. |
| job | The only module that starts a process (`deadband run`'s job), forwarding received signals unchanged unless inherited as ignored. |
| environment | Reads environment variables once and computes job parallelism variables (`DEADBAND_HELD`, `CARGO_BUILD_JOBS`, `NEXTEST_TEST_THREADS`, `RUST_TEST_THREADS`, `CMAKE_BUILD_PARALLEL_LEVEL`, `MAKEFLAGS`). |
| throttle | The only module that lowers a process's priority (`nice 5`). |
| cli | The commands `status`, `run`, `daemon`, `top`, `commands list`, `schemas list|show`, `skills install|check|print`, and `completion print`, built on crumbkit. |
| tui | `deadband top`, behind the default-on Cargo feature `tui`: terminal guard, 1-second poll loop, pure model, and ratatui timeline/load/disk view. |

## Rules that shape the code

- Only `throttle` changes a job's priority, and only `job/forward.rs` passes
  received signals on to the job (`clippy.toml` enforces both).
- Clients fail open: if no daemon listens, if the daemon does not take the
  `Ask` request and send its first answer (`Granted` or `Queued`) within
  2 seconds, or if the daemon closes the connection, the job starts at once
  and prints one line on standard error. Once `Queued` arrives, a waiting
  job waits without a deadline until the daemon grants it or closes the
  connection.
- The daemon writes no reply while holding the queue lock (`daemon/reply.rs`),
  so a client that does not read cannot stall admission.
- The daemon stops serving when its socket file or lock file is gone or
  replaced, when its sampler panics, or when the OS refuses a thread.
- No source file outside tests is longer than 400 lines.
