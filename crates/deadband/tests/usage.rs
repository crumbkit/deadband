//! Tests of deadband's usage log through the built binary: one run leaves
//! one line, no value that the caller typed reaches the log, the four
//! `self` commands read it, `DEADBAND_USAGE_LOG=off` turns it off, and the
//! log stays within its size limit (crumbkit's KIT-8, KIT-USE-1 and
//! KIT-USE-2).
#![cfg(test)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]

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
/// each of [`PLANTED_VARIABLES`] set, and returns its output. The home
/// folder and the folders that `completion install` and `skills install`
/// write to are in the test's state directory.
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

/// Returns each command of deadband, as the words after `deadband`, with
/// each of its flags that takes a value, as `commands list` lists them.
/// A global flag that the root lists, such as `--fields`, counts for every
/// command.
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

/// Returns the words that `deadband <command> --<flag>=PLANTED` needs after
/// the plant, so that the run ends at once and changes nothing outside the
/// test: `run` gets a job that does nothing, `daemon` a refused
/// `--max-jobs`, and the service commands `--dry-run`.
fn companions(words: &[String], flag: &str) -> Vec<&'static str> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["run"] => vec!["--", "true"],
        ["daemon"] if flag != "--max-jobs" => vec!["--max-jobs=0"],
        ["service", "install" | "uninstall"] => vec!["--dry-run"],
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
            .any(|(words, flag)| words == &["self", "figures", "list"] && flag == "--fields"),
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

/// Returns each command of deadband, as the words after `deadband`, that
/// takes a positional word before any `--`, as `commands list` lists it.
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

/// Writes an executable script whose path holds PLANTED, which prints its
/// arguments, and returns its path.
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
    // Every word after `run --` is planted: the program's path, which a
    // folder named PLANTED holds, and each of its arguments, and a program
    // that is not found.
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
        &["self", PLANTED],
        &["service", PLANTED],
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
    // The listing that found the commands is the first line.
    assert_eq!(lines.len(), runs.len() + 1, "{runs:?}: {lines:?}");
    for line in &lines {
        assert!(!line.contains(PLANTED), "{line}");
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

/// The three `self` reports that print a list, each with the noun of its
/// count line. crumbkit's one-screen check skips their examples, which
/// read the last 7 days by the real clock, so these tests check their
/// count line against a fresh log.
const REPORTS: [(&[&str], &str); 3] = [
    (&["self", "usage"], "findings"),
    (&["self", "figures", "list"], "commands"),
    (&["self", "runs", "list"], "runs"),
];

/// Returns a state directory whose usage log holds runs of three commands,
/// two of which fail with a usage error, so each report has at least two
/// rows.
fn with_runs(name: &str) -> State {
    let state = State::new(name);
    for args in [
        &["commands", "list", "--json"][..],
        &["schemas", "list", "--json"],
        &["no-such-command"],
        &["status", "--no-such-flag"],
    ] {
        let _ = state.run(args);
    }
    state
}

/// Runs the report `words` with `extra` and returns its standard output and
/// standard error.
fn report(state: &State, words: &[&str], extra: &[&str]) -> (String, String) {
    let args: Vec<&str> = words.iter().chain(extra).copied().collect();
    let output = state.run(&args);
    assert!(output.status.success(), "{output:?}");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn each_self_report_that_leaves_rows_out_says_how_many_and_names_the_command_for_the_rest() {
    let state = with_runs("count-line");
    for (words, noun) in REPORTS {
        let (_, errors) = report(&state, words, &["--limit", "1"]);
        let line = errors.lines().next().unwrap_or_default();
        let command = words.join(" ");
        let end = format!(" {noun}; `deadband {command} --all` prints every one");
        assert!(
            line.starts_with("1 of ") && line.ends_with(&end),
            "deadband {command} --limit 1 printed {line:?}"
        );
    }
}

#[test]
fn each_self_report_with_all_prints_more_rows_than_one_and_no_count_line() {
    let state = with_runs("all");
    for (words, _) in REPORTS {
        let (one, _) = report(&state, words, &["--limit", "1"]);
        let (all, errors) = report(&state, words, &["--all"]);
        let command = words.join(" ");
        assert!(
            all.lines().count() > one.lines().count(),
            "deadband {command} --all printed {all:?}"
        );
        assert!(
            !errors.contains("prints every one"),
            "deadband {command} --all printed {errors:?}"
        );
    }
}
