# Running deadband

deadband has four commands that do its work. `deadband daemon` admits jobs,
`deadband run` asks the daemon before it starts a job, `deadband status`
shows the machine and the daemon's jobs, and `deadband top` draws the last
ten minutes in the terminal.

Three more commands describe deadband to a program or an agent.
`deadband commands list --all` lists every command, and
`deadband commands list --all --json --full` adds each command's
arguments and examples. `deadband schemas list` lists the ids of the
JSON documents that deadband prints, and `deadband schemas show <ID>`
prints the JSON Schema of each one.

## Installing

On macOS with Homebrew:

```sh
brew install crumbkit/tap/deadband
brew services start deadband
```

Each [GitHub release](https://github.com/crumbkit/deadband/releases) also
has an archive of the `deadband` binary for macOS on Apple silicon and for
Linux on x86_64 and aarch64, and a SHA256SUMS file that lists each
archive's checksum. Unpack the archive and put `deadband` on your `PATH`.

Or build and install the binary from a checkout:

```sh
cargo install --locked --path crates/deadband
```

Cargo puts `deadband` in `~/.cargo/bin`.

## Running the daemon at login on macOS

Homebrew users run `brew services start deadband`.

If you previously installed the login service with `deadband service install`,
unload and remove its plist before starting the Homebrew service:

```sh
launchctl bootout gui/$(id -u)/io.github.crumbkit.deadband
rm ~/Library/LaunchAgents/io.github.crumbkit.deadband.plist
brew services start deadband
```

For non-Homebrew installations, save the following launchd user agent at
`~/Library/LaunchAgents/io.github.crumbkit.deadband.plist` (adjusting
`ProgramArguments` and `YOU` to match your machine) and load it with
`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.github.crumbkit.deadband.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>io.github.crumbkit.deadband</string>
  <key>ProgramArguments</key><array>
    <string>/usr/local/bin/deadband</string><string>daemon</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ThrottleInterval</key><integer>60</integer>
  <key>StandardErrorPath</key><string>/Users/YOU/Library/Logs/deadband.log</string>
</dict></plist>
```

## Running jobs through the daemon

Start the daemon in a terminal if you are not running it as a service:

```sh
deadband daemon --max-jobs 2
```

Then start each heavy job through `deadband run`, with the job's command
after `--`:

```sh
deadband run --label tests -- cargo nextest run
```

`deadband run` waits in FIFO order until the daemon admits the job, lowers
its priority to nice 5 (leaving higher nice values untouched), runs the job
with its own standard input, output and error, and exits with the job's exit
status. A job that a signal ended exits with 128 plus the signal's number,
as a shell reports it. When the program is not found, `deadband run` exits
with 127, and when the program is found but cannot start, it exits with 126,
as `env` and `timeout` do.

`--try` asks the daemon for a place without waiting:

```sh
deadband run --try -- cargo nextest run
```

When headroom allows and no other job waits ahead in the queue, `--try`
runs the job just like `deadband run`. When the daemon cannot admit the job
right now, `--try` does not enqueue it, prints one line naming the hold
reason on standard error, and exits with 75 (`EX_TEMPFAIL`). If the child
command starts and exits with 75 itself, `deadband run --try` exits with 75
as well. When no daemon is running or reachable, `--try` fails open and
starts the job. `--try` conflicts with `--now`.

`--now` starts the job at once, whatever the load, the queue or the free
disk is:

```sh
deadband run --now -- cargo nextest run
```

The line that `deadband run` prints while a job waits names the flag. The
daemon counts the job as running, even past `--max-jobs`, so `deadband
status` shows it and the jobs that wait see its place and its threads. The
job gets the [threads](#threads) of a job that starts without the daemon and
gets `DEADBAND_HELD=1`, so a `deadband run` inside it does not wait either.
When no daemon can be told, the job starts all the same and `deadband run`
says in one line that no daemon counts it. A coding agent keeps to the
queue, and uses `--now` only when a person asks for it.

When `deadband run` receives a SIGTERM, SIGINT, SIGHUP, SIGQUIT, SIGUSR1 or
SIGUSR2, it passes the same signal on to the job unchanged, keeps waiting,
and exits with the job's status, so a `kill` of `deadband run` ends the job
(exit 143 for SIGTERM, 130 for SIGINT, 129 for SIGHUP) and the daemon records
the job as ended. A signal that `deadband run` inherited as ignored, such as
SIGHUP under `nohup`, stays ignored and is not passed on.

The daemon samples memory pressure, the 1-minute load average and the free
space of the disk that holds `$HOME` once a second. On macOS it reads load,
memory pressure and swap from the kernel via `getloadavg` and `sysctlbyname`;
on Linux it reads `/proc/loadavg`, `/proc/pressure/memory` (falling back to
`MemAvailable`/`MemTotal` in `/proc/meminfo` when PSI is unavailable), swap
from `/proc/meminfo`, and disk space via `statvfs`. It admits a waiting job
when all of these hold:

- Fewer than `--max-jobs` jobs run. The default for `--max-jobs` is a
  quarter of the logical cores, rounded up, and at least 1, so a machine
  with 14 cores runs 4 jobs at once.
- The disk has at least 20 GiB free, and its free space is at least 3% of
  the disk. On disks of at least 200 GiB, concurrent jobs also step down
  smoothly before the critical floor: under 35 GiB caps at 1 job, under
  50 GiB caps at 2 jobs, under 65 GiB caps at 3 jobs, and 65 GiB or more
  allows full `--max-jobs`. Smaller disks enforce the 20 GiB / 3% critical
  floor without graduated caps.
- Memory pressure is normal.
- The 1-minute load average, plus the threads of each running job that
  started in the last 60 seconds, is below the number of logical cores.

A job that arrives while nothing runs starts unless the disk is critically
low, so one job never waits forever on load or memory. A job counts as
running while its Unix socket connection stays open. A waiting job prints
one line on standard error that says why it waits and how many jobs start
before it. An unreadable disk holds no job, and the daemon's log says why.

## Watching the last ten minutes

`deadband top` opens a read-only view in the terminal. Each job is one row
that shows when it waited, when it ran and how it ended, and the view holds a
line for the load and a line for what held jobs, on one time axis. Press `q`
or Ctrl-C to quit. The terminal must be at least 80 columns by 16 lines.

Left of the load graph, the view shows the current load, the number of
cores, and the free space of the disk that holds `$HOME` in whole GiB, red
while admission holds jobs for it, or `-` when the disk cannot be read.

The rows come from the daemon, which remembers the last 64 jobs that ended,
in memory only, so a restart forgets them. The load and the holds come from
the view's own polls, once a second, so they start empty when the view opens.
A program that embeds the deadband library sets `default-features = false`
to leave the view out.

## Workspaces and short commands

`deadband status` and `deadband top` name each job by its workspace and its
label, and show its short command in place of its full command line.

The workspace is the name of the nearest directory, at or above the job's
working directory, that holds a regular file named `.deadband-workspace`.
The daemon walks up at most 64 directories, and a marker that is a directory
or a symbolic link does not count. A program that embeds deadband can name
the workspace in `Asked::workspace`, and the daemon keeps that name.

The short command is the program's file name when it is plain lowercase
ASCII (letters, digits, `.`, `-`, `_`, at most 32 bytes), after skipping any
leading `env NAME=value` prefix. Arguments never appear in the short command.

## Threads

The daemon gives each job a number of threads: the logical cores divided
by `--max-jobs`, and at least 1. `deadband run` sets these variables to the
job's threads, and leaves each one that its caller already set:

| Variable | Value |
| --- | --- |
| `CARGO_BUILD_JOBS` | the threads |
| `NEXTEST_TEST_THREADS` | the threads |
| `RUST_TEST_THREADS` | the threads |
| `CMAKE_BUILD_PARALLEL_LEVEL` | the threads |
| `MAKEFLAGS` | `-j` and the threads |

A job that starts at once because the daemon cannot be asked still gets
these variables, with the threads of the default `--max-jobs`.

## Jobs inside jobs

`deadband run` sets `DEADBAND_HELD=1` for a job the daemon granted and for a
job that `--now` starts. A `deadband run` that finds `DEADBAND_HELD` set
runs its job at once without asking the daemon, because the job that started
it already holds a place.

`DEADBAND_HELD` and `DEADBAND_BYPASS` each take effect when the variable is
set to a value that is neither empty nor `0`.

`DEADBAND_BYPASS=1` makes `deadband run` run its job at once without asking
the daemon and without setting its threads or its priority. The daemon does
not count that job, so prefer `--now` for a single job.

## When the daemon cannot be asked

`deadband run` fails open when no daemon listens, when the daemon does not
take the `Ask` request and send its first answer (`Granted` or `Queued`)
within 2 seconds, or when the daemon closes the connection. Once `Queued`
arrives, a waiting job waits without a deadline until the daemon grants it
or closes the connection. When the daemon restarts, open connections close:
queued jobs fail open and start immediately, and running jobs continue and
exit with their own exit codes without reseating. In each fail-open case
`deadband run` prints one line on standard error that says why.

When the probe cannot read the machine, or when the sampler stalls for more
than 5 sample intervals, the daemon treats the probe as failed and admits
each job as soon as a place is free, and its log says why. The daemon stops
serving when its socket file or lock file is gone or replaced (checked every
60 samples and whenever the reading goes stale), when its sampler panics, or
when the operating system refuses a thread.

## Embedding deadband in a program

A Rust program that links the `deadband` library with
`default-features = false` drops the `cli` and `tui` features (and all
`crumbkit`, `clap`, `schemars`, `signal-hook` and `ratatui` dependencies)
and asks for admission through `admit`, `admit_try` or `start_now`:

```rust,ignore
use deadband::admission::{Asked, admit};
use deadband::environment::Environment;

let socket = deadband::socket::path_in_user_directory(
    |name| std::env::var_os(name),
    deadband::probe::user_temp_dir,
);
let environment = Environment::read(|name| std::env::var_os(name), std::env::current_dir().ok());
let cores = std::thread::available_parallelism().ok();

let asked = Asked {
    socket: &socket,
    environment: &environment,
    cores,
    label: "tests",
    command: "cargo nextest run",
    workspace: Some("triage"),
};
let mut notify = |line: &str| eprintln!("deadband: {line}");
let admitted = admit(&asked, &mut notify);
let status = start_the_job(admitted.variables());
admitted.end(status.code());
```

## Where the socket is

The daemon listens on a Unix socket, and `run`, `status` and `top` connect
to it. deadband takes the socket's path from the first of these that is set
and not empty:

| Variable | Socket |
| --- | --- |
| `DEADBAND_SOCKET` | the path it names |
| `DEADBAND_SOCKET_DIR` | `deadband.sock` in that directory |
| `getconf DARWIN_USER_TEMP_DIR` (macOS only) | `deadband.sock` in that directory, whatever `TMPDIR` is |
| `TMPDIR` | `deadband.sock` in that directory |
| `XDG_RUNTIME_DIR` | `deadband.sock` in its `deadband` subdirectory |

When none is set, the socket is `/tmp/deadband-<uid>/deadband.sock`, where
`<uid>` is your numeric user id. The daemon checks ownership and 0700 mode
on any fallback directory it creates, holds an exclusive lock on
`<socket>.lock`, and clients verify peer uid before sending any command.
