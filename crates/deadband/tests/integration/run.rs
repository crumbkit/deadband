//! Tests of `deadband run` and `deadband daemon` through the built binary.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

/// A socket path in the temporary directory. Dropping it removes the
/// socket and its lock file.
struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(deadband::daemon::lock_path(&self.0));
    }
}

/// Returns a socket path in the temporary directory that only `name` uses.
fn socket(name: &str) -> Socket {
    Socket(std::env::temp_dir().join(format!("db-it-{}-{name}.sock", std::process::id())))
}

/// The variables that the environment of the test's caller may set and
/// that change what `deadband run` does.
const CALLER_VARIABLES: [&str; 7] = [
    "DEADBAND_HELD",
    "DEADBAND_BYPASS",
    "CARGO_BUILD_JOBS",
    "NEXTEST_TEST_THREADS",
    "RUST_TEST_THREADS",
    "CMAKE_BUILD_PARALLEL_LEVEL",
    "MAKEFLAGS",
];

/// Returns a `deadband` command whose daemon socket is `socket`, without
/// the variables of [`CALLER_VARIABLES`] and with its usage log off.
fn deadband(socket: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
    command
        .args(args)
        .env("DEADBAND_SOCKET", socket)
        .env("DEADBAND_USAGE_LOG", "off");
    for name in CALLER_VARIABLES {
        command.env_remove(name);
    }
    command
}

/// A daemon that the test started, which the test stops when it ends.
struct Daemon {
    child: Child,
}

impl Daemon {
    fn start(socket: &Path, max_jobs: &str) -> Self {
        let mut daemon = deadband(socket, &["daemon", "--max-jobs", max_jobs])
            .stderr(Stdio::piped())
            .spawn()
            .expect("the daemon starts");
        let err = daemon.stderr.take().expect("piped");
        let mut first = String::new();
        BufReader::new(err).read_line(&mut first).expect("reads");
        assert!(first.contains("listens on"), "{first}");
        Self { child: daemon }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn piped_job(socket: &Path, script: &str) -> Command {
    let mut run = deadband(socket, &["run", "--", "sh", "-c", script]);
    run.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    run
}

fn line(stream: impl Read) -> std::io::Result<String> {
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(line)
}

fn output(mut command: Command) -> Output {
    command.output().expect("deadband runs")
}

fn nice_of(pid: &str) -> i32 {
    let ps = Command::new("ps")
        .args(["-o", "nice=", "-p", pid])
        .output()
        .expect("ps runs");
    String::from_utf8(ps.stdout)
        .expect("UTF-8")
        .trim()
        .parse()
        .expect("ps prints a number")
}

#[test]
fn a_granted_job_on_a_daemon_of_two_jobs_gets_half_the_cores_as_its_build_jobs() {
    let socket = socket("half");
    let _daemon = Daemon::start(&socket.0, "2");
    let run = output(deadband(
        &socket.0,
        &["run", "--", "sh", "-c", "echo $CARGO_BUILD_JOBS"],
    ));
    assert!(run.status.success(), "{run:?}");
    let cores = std::thread::available_parallelism().expect("the cores read");
    let half = (cores.get() / 2).max(1);
    assert_eq!(
        String::from_utf8(run.stdout).expect("UTF-8"),
        format!("{half}\n")
    );
}

#[test]
fn a_job_keeps_a_nice_value_above_5_that_its_caller_set() {
    let socket = socket("nicer");
    let caller = nice_of(&std::process::id().to_string());
    let mut command = Command::new("nice");
    let increment = (6 - caller).max(1);
    command
        .args(["-n", &increment.to_string()])
        .args([env!("CARGO_BIN_EXE_deadband"), "run", "--"])
        .args(["sh", "-c", "ps -o nice= -p $$"])
        .env("DEADBAND_SOCKET", &socket.0)
        .env("DEADBAND_USAGE_LOG", "off");
    let run = output(command);
    let nice = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(
        nice.trim().parse::<i32>().ok(),
        Some(caller + increment),
        "{run:?}"
    );
}

#[test]
fn a_job_runs_at_nice_5() {
    let socket = socket("nice");
    let _daemon = Daemon::start(&socket.0, "2");
    let caller = nice_of(&std::process::id().to_string());
    let run = output(deadband(
        &socket.0,
        &["run", "--", "sh", "-c", "ps -o nice= -p $$"],
    ));
    let nice = String::from_utf8(run.stdout).expect("UTF-8");
    assert_eq!(nice.trim().parse::<i32>().ok(), Some(caller.max(5)));
}

#[test]
fn run_without_a_daemon_exits_with_the_command_and_says_in_one_line_that_the_daemon_is_not_running()
{
    let socket = socket("none");
    let mut run = deadband(&socket.0, &["run", "--", "true"]);
    let output = run.output().expect("deadband runs");
    assert!(output.status.success(), "{output:?}");
    let err = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("the daemon is not running"), "{err}");
}

#[test]
fn run_with_try_grants_when_room_exits_75_when_busy_and_fails_open_without_a_daemon() {
    let no_daemon = socket("try-none");
    let open = output(deadband(&no_daemon.0, &["run", "--try", "--", "true"]));
    assert!(open.status.success(), "{open:?}");
    let open_err = String::from_utf8_lossy(&open.stderr);
    assert!(open_err.contains("the daemon is not running"), "{open_err}");

    let socket = socket("try-busy");
    let _daemon = Daemon::start(&socket.0, "1");
    let granted = output(deadband(&socket.0, &["run", "--try", "--", "true"]));
    assert!(granted.status.success(), "{granted:?}");

    let mut held = piped_job(&socket.0, "echo started; cat")
        .spawn()
        .expect("the holding job starts");
    assert_eq!(
        line(held.stdout.take().expect("piped")).expect("reads"),
        "started\n"
    );

    let busy = output(deadband(&socket.0, &["run", "--try", "--", "true"]));
    assert_eq!(busy.status.code(), Some(75), "{busy:?}");
    let busy_err = String::from_utf8_lossy(&busy.stderr);
    assert_eq!(busy_err.lines().count(), 1, "{busy_err}");
    assert!(
        busy_err.contains("the daemon already runs 1 job"),
        "{busy_err}"
    );

    drop(held.stdin.take().expect("piped"));
    assert!(held.wait().expect("the holding job ends").success());
}

#[test]
fn a_job_whose_daemon_stops_ends_normally_with_its_own_exit_code() {
    let socket = socket("gone");
    let socket = &socket.0;
    let daemon = Daemon::start(socket, "1");
    let mut run = piped_job(socket, "echo started; cat; exit 7")
        .spawn()
        .expect("the run starts");
    assert_eq!(
        line(run.stdout.take().expect("piped")).expect("reads"),
        "started\n"
    );

    drop(daemon);
    drop(run.stdin.take().expect("piped"));

    let ended = run.wait_with_output().expect("the run ends");
    assert_eq!(ended.status.code(), Some(7), "{ended:?}");
    assert_eq!(String::from_utf8_lossy(&ended.stderr), "");
}

#[test]
fn the_socket_helper_removes_the_socket_and_its_lock_file_when_it_ends() {
    let path = {
        let socket = socket("removed");
        let _daemon = Daemon::start(&socket.0, "1");
        assert!(socket.0.exists());
        socket.0.clone()
    };
    assert!(!path.exists());
    assert!(!deadband::daemon::lock_path(&path).exists());
}

#[cfg(feature = "tui")]
#[test]
fn top_refuses_a_pipe_and_names_status() {
    let socket = socket("top-pipe");
    let output = deadband(&socket.0, &["top"])
        .output()
        .expect("the binary runs");
    assert_eq!(output.status.code(), Some(5));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("deadband status"), "{err}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains('\u{1b}'));
}

mod forwarding {
    use std::process::{Command, ExitStatus, Stdio};

    use rustix::process::{Pid, Signal, kill_process, test_kill_process};

    use super::{deadband, line, socket};

    #[derive(Clone, Copy)]
    enum To {
        Run,
        Job,
    }

    fn send_in_order(mut command: Command, signals: &[(To, Signal)]) -> (ExitStatus, bool) {
        let mut run = command
            .args(["--", "sh", "-c", "echo $$; exec sleep 30"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the run starts");
        let job = line(run.stdout.take().expect("piped")).expect("reads");
        let job: i32 = job.trim().parse().expect("the job prints its pid");
        let job = Pid::from_raw(job).expect("a pid is positive");
        let wrapper = i32::try_from(run.id()).expect("a pid fits in i32");
        let wrapper = Pid::from_raw(wrapper).expect("a pid is positive");
        for &(to, signal) in signals {
            let pid = match to {
                To::Run => wrapper,
                To::Job => job,
            };
            kill_process(pid, signal).expect("the signal is sent");
        }
        let ended = run.wait().expect("the run ends");
        let still_runs = test_kill_process(job).is_ok();
        if still_runs {
            let _ = kill_process(job, Signal::KILL);
        }
        (ended, still_runs)
    }

    fn ends_the_job(name: &str, signal: Signal) {
        let socket = socket(name);
        let (ended, still_runs) =
            send_in_order(deadband(&socket.0, &["run"]), &[(To::Run, signal)]);
        assert!(
            !still_runs,
            "the job outlived deadband run after {signal:?}"
        );
        assert_eq!(ended.code(), Some(128 + signal.as_raw()), "{ended:?}");
    }

    #[test]
    fn a_sighup_sent_to_deadband_run_ends_its_job_and_deadband_run_exits_129() {
        ends_the_job("hup", Signal::HUP);
    }

    #[test]
    fn a_sigquit_sent_to_deadband_run_ends_its_job_and_deadband_run_exits_131() {
        ends_the_job("quit", Signal::QUIT);
    }

    #[test]
    fn a_sigusr1_sent_to_deadband_run_ends_its_job_and_deadband_run_exits_with_its_number() {
        ends_the_job("usr1", Signal::USR1);
    }

    #[test]
    fn a_sigusr2_sent_to_deadband_run_ends_its_job_and_deadband_run_exits_with_its_number() {
        ends_the_job("usr2", Signal::USR2);
    }

    #[test]
    fn a_sigterm_sent_to_deadband_run_still_ends_its_job_and_deadband_run_exits_143() {
        ends_the_job("term", Signal::TERM);
    }

    #[test]
    fn a_sigint_sent_to_deadband_run_still_ends_its_job_and_deadband_run_exits_130() {
        ends_the_job("int", Signal::INT);
    }

    fn under_nohup(run: &Command) -> Command {
        let mut command = Command::new("nohup");
        command.arg(run.get_program()).args(run.get_args());
        for (name, value) in run.get_envs() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
    }

    #[test]
    fn under_nohup_a_sighup_to_deadband_run_or_its_job_leaves_the_job_running_until_a_sigterm() {
        let socket = socket("nohup");
        let run = under_nohup(&deadband(&socket.0, &["run"]));
        let signals = [
            (To::Run, Signal::HUP),
            (To::Job, Signal::HUP),
            (To::Run, Signal::TERM),
        ];
        let (ended, still_runs) = send_in_order(run, &signals);
        assert!(!still_runs, "the job outlived deadband run");
        assert_eq!(ended.code(), Some(143), "{ended:?}");
    }

    #[test]
    fn without_nohup_a_sighup_to_the_job_ends_it_before_a_sigterm_to_deadband_run() {
        let socket = socket("no-nohup");
        let run = deadband(&socket.0, &["run"]);
        let signals = [(To::Job, Signal::HUP), (To::Run, Signal::TERM)];
        let (ended, still_runs) = send_in_order(run, &signals);
        assert!(!still_runs, "the job outlived deadband run");
        assert_eq!(ended.code(), Some(129), "{ended:?}");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod probed {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::{Daemon, deadband, line, socket};

    #[test]
    fn with_one_job_at_a_time_a_second_run_waits_for_the_first_and_status_shows_both() {
        let socket = socket("two");
        let socket = &socket.0;
        let _daemon = Daemon::start(socket, "1");

        let started = Instant::now();
        let script = "echo started; sleep 2";
        let mut first = deadband(socket, &["run", "--", "sh", "-c", script])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the first run starts");
        let first_out = first.stdout.take().expect("piped");
        assert_eq!(line(first_out).expect("reads"), "started\n");
        let mut second = deadband(socket, &["run", "--", "sleep", "2"])
            .stderr(Stdio::piped())
            .spawn()
            .expect("the second run starts");
        let second_err = second.stderr.take().expect("piped");
        let waits = line(second_err).expect("reads");
        assert!(
            waits.contains("the job waits because the daemon already runs 1 job"),
            "{waits}"
        );

        let status = deadband(socket, &["status"]).output().expect("status runs");
        let status = String::from_utf8(status.stdout).expect("UTF-8");
        assert!(
            status.contains("daemon: 1 running, 1 waiting, at most 1 at once"),
            "{status}"
        );

        assert!(first.wait().expect("the first run ends").success());
        assert!(second.wait().expect("the second run ends").success());
        assert!(started.elapsed() >= Duration::from_secs(4));
    }

    #[test]
    fn a_job_run_inside_a_workspace_shows_its_workspace_and_short_command_in_status() {
        let socket = socket("workspace");
        let socket = &socket.0;
        let root = std::env::temp_dir().join(format!("db-it-{}-ws", std::process::id()));
        let checkout = root.join("triage").join("api");
        std::fs::create_dir_all(&checkout).expect("the checkout is made");
        std::fs::write(root.join("triage").join(".deadband-workspace"), "")
            .expect("the marker writes");
        let _daemon = Daemon::start(socket, "1");
        let mut run = deadband(
            socket,
            &[
                "run",
                "--label",
                "tests",
                "--",
                "sh",
                "-c",
                "echo started; cat",
            ],
        );
        let mut job = run
            .current_dir(&checkout)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the run starts");
        assert_eq!(
            line(job.stdout.take().expect("piped")).expect("reads"),
            "started\n"
        );
        let status = deadband(socket, &["status"]).output().expect("status runs");
        let status = String::from_utf8(status.stdout).expect("UTF-8");
        drop(job.stdin.take().expect("piped"));
        assert!(job.wait().expect("the run ends").success());
        let _ = std::fs::remove_dir_all(&root);
        let running = status
            .lines()
            .find(|line| line.starts_with("running: "))
            .unwrap_or_else(|| panic!("no running line: {status}"));
        assert!(
            running.starts_with("running: triage · tests (pid "),
            "{status}"
        );
        assert!(running.ends_with("): sh"), "{status}");
        assert!(!status.contains("echo started"), "{status}");
    }

    #[test]
    fn a_run_inside_the_job_that_holds_the_only_place_runs_at_once() {
        let socket = socket("nested");
        let socket = &socket.0;
        let _daemon = Daemon::start(socket, "1");
        let started = Instant::now();
        let deadband_path = env!("CARGO_BIN_EXE_deadband");
        let run = deadband(socket, &["run", "--", deadband_path, "run", "--", "true"])
            .output()
            .expect("deadband runs");
        assert!(run.status.success(), "{run:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
