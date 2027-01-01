//! Tests of a `--label` that holds a control character, through the built
//! binary and a daemon that the test starts on a socket of its own.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const CALLER_VARIABLES: [&str; 2] = ["DEADBAND_HELD", "DEADBAND_BYPASS"];

struct Daemon {
    child: Child,
    socket: PathBuf,
}

impl Daemon {
    fn start(name: &str) -> Self {
        let socket = std::env::temp_dir().join(format!("db-lb-{}-{name}.sock", std::process::id()));
        let mut child = deadband(&socket, &["daemon", "--max-jobs", "1"])
            .stderr(Stdio::piped())
            .spawn()
            .expect("the daemon starts");
        let mut first = String::new();
        BufReader::new(child.stderr.take().expect("piped"))
            .read_line(&mut first)
            .expect("the log reads");
        assert!(first.contains("listens on"), "{first}");
        Self { child, socket }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(deadband::daemon::lock_path(&self.socket));
    }
}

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

#[test]
fn a_run_whose_label_holds_a_line_feed_is_admitted_and_status_lists_it_as_one_row() {
    let daemon = Daemon::start("newline");
    let mut run = deadband(
        &daemon.socket,
        &[
            "run",
            "--label",
            "a\nb",
            "--",
            "sh",
            "-c",
            "echo started; cat",
        ],
    )
    .current_dir(std::env::temp_dir())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("the run starts");
    let mut started = String::new();
    BufReader::new(run.stdout.take().expect("piped"))
        .read_line(&mut started)
        .expect("the job's output reads");
    assert_eq!(started, "started\n");

    let status = deadband(&daemon.socket, &["status"])
        .output()
        .expect("status runs");
    let status = String::from_utf8(status.stdout).expect("UTF-8");
    drop(run.stdin.take().expect("piped"));
    let ended = run.wait_with_output().expect("the run ends");
    assert!(ended.status.success(), "{ended:?}");
    assert_eq!(String::from_utf8_lossy(&ended.stderr), "");

    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return;
    }
    let running: Vec<&str> = status
        .lines()
        .filter(|line| line.starts_with("running: "))
        .collect();
    assert_eq!(running.len(), 1, "{status}");
    let row = running.first().expect("one row");
    assert!(row.starts_with("running: a b (pid "), "{status}");
    assert!(
        status.contains("daemon: 1 running, 0 waiting, at most 1 at once"),
        "{status}"
    );
    assert!(
        !status
            .lines()
            .any(|line| line == "b" || line.starts_with("b ")),
        "{status}"
    );
}
