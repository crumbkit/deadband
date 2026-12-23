//! Tests of deadband's usage log through the built binary: one run leaves
//! one line, no value that the caller typed reaches the log, the four
//! `self` commands read it, `DEADBAND_USAGE_LOG=off` turns it off, and the
//! log stays within its size limit (crumbkit's KIT-8, KIT-USE-1 and
//! KIT-USE-2).
#![cfg(test)]
#![expect(
    clippy::disallowed_methods,
    reason = "the test runs the built binary as a person would, and reads and writes the usage log in a state directory of its own"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The word that each test types wherever a caller types a value. No line
/// of the log may hold it.
const PLANTED: &str = "PLANTED";

/// A state directory of the test's own, which `XDG_STATE_HOME` names.
/// Dropping it removes the directory, the socket path the test named and
/// the configuration directory.
struct State {
    /// The directory that holds `deadband/usage.jsonl`.
    root: PathBuf,
}

impl State {
    /// Returns an empty state directory that only `name` uses.
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("db-usage-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the state directory is made");
        Self { root }
    }

    /// The directory that deadband keeps its usage log in.
    fn directory(&self) -> PathBuf {
        self.root.join("deadband")
    }

    /// The usage log's file.
    fn log(&self) -> PathBuf {
        self.directory().join("usage.jsonl")
    }

    /// Returns each line of the usage log.
    fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.log())
            .expect("the usage log reads")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Returns a `deadband` command that writes its usage log here, asks
    /// no daemon and reads no configuration of the person who runs the
    /// test.
    fn deadband(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
        command
            .args(args)
            .env("XDG_STATE_HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("DEADBAND_SOCKET", self.root.join("no-daemon.sock"))
            .env_remove("DEADBAND_USAGE_LOG")
            .env_remove("DEADBAND_HELD")
            .env_remove("DEADBAND_BYPASS");
        command
    }

    /// Runs `deadband` with `args` and returns its output.
    fn run(&self, args: &[&str]) -> Output {
        self.deadband(args).output().expect("deadband runs")
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Returns the command path that the log's line records.
fn command_of(line: &str) -> String {
    let record: serde_json::Value = serde_json::from_str(line).expect("each line is JSON");
    record
        .get("command")
        .and_then(serde_json::Value::as_str)
        .expect("each line names its command")
        .to_owned()
}

#[test]
fn one_run_leaves_exactly_one_line() {
    let state = State::new("one-line");
    let output = state.run(&["commands", "list", "--json", "--no-input"]);
    assert!(output.status.success(), "{output:?}");
    let lines = state.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        command_of(lines.first().expect("one line")),
        "commands list"
    );
}

/// The variables that each planted run sets to a value no line may hold:
/// an unrelated variable, the session id a coding agent gives, TRACESTATE,
/// a program-name variable that the log refuses because it is upper case,
/// and a malformed TRACEPARENT.
///
/// Two fields copy an environment value on purpose, and these plants stay
/// out of both: `program` holds DEADBAND_PROGRAM only when it is a valid
/// program name (1 to 32 lower-case letters, digits, `-` and `_`), and
/// `trace` and `parent` hold the trace id and parent span id of a valid
/// TRACEPARENT.
const PLANTED_VARIABLES: [(&str, &str); 5] = [
    ("DEADBAND_TEST_UNRELATED", PLANTED),
    ("CLAUDE_CODE_SESSION_ID", PLANTED),
    ("TRACESTATE", "vendor=PLANTED"),
    ("DEADBAND_PROGRAM", PLANTED),
    ("TRACEPARENT", PLANTED),
];

/// Runs `deadband` with `args` from a working directory named PLANTED, with
/// each of [`PLANTED_VARIABLES`] set, and returns its output.
fn planted(state: &State, args: &[&str]) -> Output {
    let directory = state.root.join(PLANTED);
    std::fs::create_dir_all(&directory).expect("the working directory is made");
    let mut command = state.deadband(args);
    command.current_dir(&directory);
    for (name, value) in PLANTED_VARIABLES {
        command.env(name, value);
    }
    command.output().expect("deadband runs")
}

#[test]
fn values_planted_in_the_arguments_the_environment_and_after_run_dashes_never_reach_the_log() {
    let state = State::new("planted");
    // `deadband run`'s job reads the environment, and its words are values
    // the caller typed, so none of them may reach the line.
    let job = ["--", "sh", "-c", "echo \"$0\"", PLANTED];
    let separate: Vec<&str> = ["run", "--label", PLANTED].into_iter().chain(job).collect();
    let joined: Vec<&str> = ["run", "--label=PLANTED"].into_iter().chain(job).collect();
    for args in [&separate, &joined] {
        let run = planted(&state, args);
        assert!(run.status.success(), "{args:?}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout), format!("{PLANTED}\n"));
    }
    let refused = planted(
        &state,
        &["schemas", "show", "--json", "--no-input", "--", PLANTED],
    );
    assert!(!refused.status.success(), "{refused:?}");
    let since = planted(
        &state,
        &["self", "usage", "--json", "--no-input", "--since=PLANTED"],
    );
    assert!(!since.status.success(), "{since:?}");

    let lines = state.lines();
    let commands: Vec<String> = lines.iter().map(|line| command_of(line)).collect();
    assert_eq!(
        commands,
        ["run", "run", "schemas show", "self usage"],
        "{lines:?}"
    );
    for line in &lines {
        assert!(!line.contains(PLANTED), "{line}");
        assert!(!line.contains("echo"), "{line}");
        assert!(!line.contains("\"sh\""), "{line}");
    }
}

#[test]
fn each_self_command_exits_with_0_as_json_without_input() {
    let state = State::new("self");
    let _ = state.run(&["commands", "list", "--json", "--no-input"]);
    for command in [
        &["self", "usage"][..],
        &["self", "figures", "list"],
        &["self", "runs", "list"],
        &["self", "runs", "export"],
    ] {
        let args: Vec<&str> = command
            .iter()
            .copied()
            .chain(["--json", "--no-input"])
            .collect();
        let output = state.run(&args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(!output.stdout.is_empty(), "{args:?}: {output:?}");
    }
}

#[test]
fn self_usage_help_names_the_log_file_and_deadbands_own_variable() {
    let state = State::new("help");
    let output = state.run(&["self", "usage", "--help"]);
    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("usage.jsonl"), "{help}");
    assert!(help.contains("DEADBAND_USAGE_LOG"), "{help}");
    assert!(!help.contains("crumbkit"), "{help}");
}

#[test]
fn the_off_switch_creates_no_directory() {
    let state = State::new("off");
    let output = state
        .deadband(&["commands", "list", "--json", "--no-input"])
        .env("DEADBAND_USAGE_LOG", "off")
        .output()
        .expect("deadband runs");
    assert!(output.status.success(), "{output:?}");
    assert!(
        !state.directory().exists(),
        "{}",
        state.directory().display()
    );
}

/// Fills `log` with whole lines of about 1 KiB until it holds more than
/// `bytes`.
fn fill(log: &Path, bytes: usize) {
    std::fs::create_dir_all(log.parent().expect("a directory")).expect("the directory is made");
    let line = format!(
        "{{\"schema\":\"deadband/usage/v1\",\"command\":\"status\",\"pad\":\"{}\"}}\n",
        "x".repeat(1000)
    );
    let mut file = std::fs::File::create(log).expect("the log is made");
    let mut written = 0;
    while written <= bytes {
        file.write_all(line.as_bytes()).expect("the log is written");
        written += line.len();
    }
}

#[test]
fn a_log_past_10_mb_keeps_its_newest_5_mb_after_the_next_run() {
    let state = State::new("cap");
    fill(&state.log(), 10_000_000);
    let output = state.run(&["commands", "list", "--json", "--no-input"]);
    assert!(output.status.success(), "{output:?}");
    let size = std::fs::metadata(state.log())
        .expect("the log is there")
        .len();
    // The trim keeps the newest whole lines that fit in 5 MB, and this
    // run's line of at most 1 KiB may follow them.
    assert!(size <= 5_000_000 + 1024, "{size}");
    let lines = state.lines();
    assert_eq!(command_of(lines.last().expect("a line")), "commands list");
}
