//! Tests of deadband's usage log through the built binary: one run leaves
//! one line, no value that the caller typed reaches the log,
//! `DEADBAND_USAGE_LOG=off` turns it off, and the log stays within its size
//! limit.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PLANTED: &str = "PLANTED";

struct State {
    root: PathBuf,
}

impl State {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("db-usage-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the state directory is made");
        Self { root }
    }

    fn directory(&self) -> PathBuf {
        self.root.join("deadband")
    }

    fn log(&self) -> PathBuf {
        self.directory().join("usage.jsonl")
    }

    fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.log())
            .expect("the usage log reads")
            .lines()
            .map(str::to_owned)
            .collect()
    }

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

    fn run(&self, args: &[&str]) -> Output {
        self.deadband(args).output().expect("deadband runs")
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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

const PLANTED_VARIABLES: [(&str, &str); 5] = [
    ("DEADBAND_TEST_UNRELATED", PLANTED),
    ("CLAUDE_CODE_SESSION_ID", PLANTED),
    ("TRACESTATE", "vendor=PLANTED"),
    ("DEADBAND_PROGRAM", PLANTED),
    ("TRACEPARENT", PLANTED),
];

fn planted(state: &State, args: &[&str]) -> Output {
    let directory = state.root.join(PLANTED);
    std::fs::create_dir_all(&directory).expect("the working directory is made");
    let mut command = state.deadband(args);
    command
        .current_dir(&directory)
        .env("HOME", state.root.join("home"))
        .env("XDG_DATA_HOME", state.root.join("data"))
        .env("CODEX_HOME", state.root.join("codex"))
        .env_remove("SHELL");
    for (name, value) in PLANTED_VARIABLES {
        command.env(name, value);
    }
    command.output().expect("deadband runs")
}

fn value_flags(state: &State) -> Vec<(Vec<String>, String)> {
    let output = state.run(&[
        "commands",
        "list",
        "--json",
        "--full",
        "--all",
        "--no-input",
    ]);
    assert!(output.status.success(), "{output:?}");
    let listing: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let commands = listing["data"].as_array().expect("a list of commands");
    let takes_value = |argument: &serde_json::Value| {
        let name = argument["name"].as_str().unwrap_or_default();
        let named = argument["value_names"]
            .as_array()
            .is_some_and(|names| !names.is_empty());
        (name.starts_with("--") && named).then(|| name.to_owned())
    };
    let global: Vec<String> = commands
        .iter()
        .flat_map(|command| command["arguments"].as_array().cloned().unwrap_or_default())
        .filter(|argument| argument["global"] == true)
        .filter_map(|argument| takes_value(&argument))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut pairs = Vec::new();
    for command in commands {
        let path = command["path"].as_str().expect("a path");
        let words: Vec<String> = path.split(' ').skip(1).map(str::to_owned).collect();
        let mut flags: std::collections::BTreeSet<String> = command["arguments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(takes_value)
            .collect();
        flags.extend(global.iter().cloned());
        pairs.extend(flags.into_iter().map(|flag| (words.clone(), flag)));
    }
    pairs
}

fn companions(words: &[String], flag: &str) -> Vec<&'static str> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["run"] => vec!["--", "true"],
        ["daemon"] if flag != "--max-jobs" => vec!["--max-jobs=0"],
        _ => Vec::new(),
    }
}

#[test]
fn every_flag_that_takes_a_value_keeps_a_planted_flag_equals_value_out_of_the_log() {
    let state = State::new("flags");
    let pairs = value_flags(&state);
    assert!(
        pairs
            .iter()
            .any(|(words, flag)| words == &["commands", "list"] && flag == "--fields"),
        "{pairs:?}"
    );
    let before = state.lines().len();
    for (words, flag) in &pairs {
        let plant = format!("{flag}={PLANTED}");
        let mut args: Vec<&str> = words.iter().map(String::as_str).collect();
        args.push(&plant);
        args.extend(companions(words, flag));
        let _ = planted(&state, &args);
    }
    let lines = state.lines();
    assert_eq!(lines.len() - before, pairs.len(), "{pairs:?}");
    for line in &lines {
        assert!(!line.contains(PLANTED), "{line}");
    }
}

#[test]
fn values_planted_in_the_arguments_the_environment_and_after_run_dashes_never_reach_the_log() {
    let state = State::new("planted");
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

    let lines = state.lines();
    let commands: Vec<String> = lines.iter().map(|line| command_of(line)).collect();
    assert_eq!(commands, ["run", "run", "schemas show"], "{lines:?}");
    for line in &lines {
        assert!(!line.contains(PLANTED), "{line}");
        assert!(!line.contains("echo"), "{line}");
        assert!(!line.contains("\"sh\""), "{line}");
    }
}

fn positional_commands(state: &State) -> Vec<Vec<String>> {
    let output = state.run(&[
        "commands",
        "list",
        "--json",
        "--full",
        "--all",
        "--no-input",
    ]);
    assert!(output.status.success(), "{output:?}");
    let listing: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    listing["data"]
        .as_array()
        .expect("a list of commands")
        .iter()
        .filter(|command| {
            command["arguments"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|argument| {
                    !argument["name"].as_str().unwrap_or("-").starts_with('-')
                        && argument["after_double_dash"] != true
                })
        })
        .map(|command| {
            let path = command["path"].as_str().expect("a path");
            path.split(' ').skip(1).map(str::to_owned).collect()
        })
        .collect()
}

fn planted_program(state: &State) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = state.root.join(PLANTED);
    std::fs::create_dir_all(&directory).expect("the folder is made");
    let program = directory.join("PLANTED-job");
    std::fs::write(&program, "#!/bin/sh\necho \"$@\"\n").expect("the script is written");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the script is executable");
    program.to_str().expect("a UTF-8 path").to_owned()
}

#[test]
fn planted_positional_words_run_words_and_unknown_names_never_reach_the_log() {
    let state = State::new("words");
    let commands = positional_commands(&state);
    assert!(
        commands.iter().any(|words| words == &["schemas", "show"]),
        "{commands:?}"
    );
    let program = planted_program(&state);
    let mut runs: Vec<Vec<String>> = commands
        .into_iter()
        .map(|mut words| {
            words.extend([PLANTED.to_owned(), format!("{PLANTED}-2")]);
            words
        })
        .collect();
    for job in [
        vec![program, PLANTED.to_owned(), format!("--{PLANTED}=x")],
        vec![format!("{PLANTED}-missing"), PLANTED.to_owned()],
    ] {
        runs.push(
            ["run", "--"]
                .into_iter()
                .map(str::to_owned)
                .chain(job)
                .collect(),
        );
    }
    for unknown in [
        &[PLANTED][..],
        &["status", "--PLANTED"],
        &["commands", "list", "--PLANTED=PLANTED"],
        &["run", "--PLANTED", "--", "true"],
    ] {
        runs.push(unknown.iter().map(|word| (*word).to_owned()).collect());
    }
    for args in &runs {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let _ = planted(&state, &args);
    }
    let lines = state.lines();
    assert_eq!(lines.len(), runs.len() + 1, "{runs:?}: {lines:?}");
    for line in &lines {
        assert!(!line.contains(PLANTED), "{line}");
    }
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
    assert!(size <= 5_000_000 + 1024, "{size}");
    let lines = state.lines();
    assert_eq!(command_of(lines.last().expect("a line")), "commands list");
}
