//! Checks that `starmap.toml` and `mxv.toml` at the repository root match
//! what deadband reads and runs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use deadband::{environment, socket};

/// Parses a flat `[section]` TOML file into a map of section name to
/// `key = raw_value` entries.
fn sections(name: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(name);
    let text = std::fs::read_to_string(&path).expect("the file is at the repository root");
    let mut result: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = header.trim().to_owned();
            result.entry(current.clone()).or_default();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            result
                .entry(current.clone())
                .or_default()
                .insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    result
}

/// Returns the `[variables.*]` tables of `starmap.toml`.
fn variables() -> BTreeMap<String, BTreeMap<String, String>> {
    sections("starmap.toml")
        .into_iter()
        .filter_map(|(header, keys)| {
            header
                .strip_prefix("variables.")
                .map(|name| (name.to_owned(), keys))
        })
        .collect()
}

/// Unquotes a single-line TOML string value.
fn unquote(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw)
}

/// Returns the unquoted string under `key` in `table`.
fn text<'a>(table: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    table.get(key).map_or("", |raw| unquote(raw))
}

/// The `type` that `starmap.toml` gives each variable.
const TYPES: [(&str, &str); 12] = [
    ("DEADBAND_SOCKET", "\"path\""),
    ("DEADBAND_SOCKET_DIR", "\"path\""),
    ("TMPDIR", "\"path\""),
    ("XDG_RUNTIME_DIR", "\"path\""),
    ("DEADBAND_HELD", "\"string\""),
    ("DEADBAND_BYPASS", "\"string\""),
    ("HOME", "{ path = { absolute = true } }"),
    ("CARGO_BUILD_JOBS", "\"string\""),
    ("NEXTEST_TEST_THREADS", "\"string\""),
    ("RUST_TEST_THREADS", "\"string\""),
    ("CMAKE_BUILD_PARALLEL_LEVEL", "\"string\""),
    ("MAKEFLAGS", "\"string\""),
];

/// Returns the lines of AGENTS.md, which lists the commands of the
/// pull-request lane.
fn lane() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../AGENTS.md");
    let text = std::fs::read_to_string(path).expect("AGENTS.md is at the repository root");
    text.lines().map(str::to_owned).collect()
}

#[test]
fn starmap_toml_declares_exactly_the_variables_that_deadband_reads() {
    let declared: BTreeSet<String> = variables().keys().cloned().collect();
    let read: BTreeSet<String> = socket::VARIABLES
        .iter()
        .chain(environment::VARIABLES)
        .map(|variable| variable.name.to_owned())
        .collect();
    assert_eq!(declared, read);
}

#[test]
fn starmap_toml_gives_every_variable_exactly_the_keys_that_deadband_uses() {
    let expected: BTreeSet<&str> = ["purpose", "effect", "type", "unset", "show", "source"]
        .into_iter()
        .collect();
    for (name, table) in variables() {
        let keys: BTreeSet<&str> = table.keys().map(String::as_str).collect();
        assert_eq!(keys, expected, "the keys of {name}");
    }
}

#[test]
fn starmap_toml_gives_every_variable_a_purpose_and_an_effect() {
    let vars = variables();
    for entry in socket::VARIABLES.iter().chain(environment::VARIABLES) {
        let table = vars.get(entry.name).expect("declared");
        assert!(
            !text(table, "purpose").is_empty(),
            "{} has no purpose",
            entry.name
        );
        assert!(
            !text(table, "effect").is_empty(),
            "{} has no effect",
            entry.name
        );
    }
}

#[test]
fn starmap_toml_effect_names_the_fallback_that_the_code_documents_for_the_socket_variables() {
    let vars = variables();
    for (name, fallback) in [
        ("DEADBAND_SOCKET", "DEADBAND_SOCKET_DIR"),
        ("DEADBAND_SOCKET_DIR", "TMPDIR"),
        ("TMPDIR", "XDG_RUNTIME_DIR"),
        ("XDG_RUNTIME_DIR", "/tmp/deadband-<uid>"),
    ] {
        let effect = text(vars.get(name).expect("declared"), "effect");
        assert!(effect.contains(fallback), "{name}: {effect}");
        let catalog = socket::VARIABLES
            .iter()
            .find(|entry| entry.name == name)
            .expect("the socket catalog lists the variable");
        assert!(
            catalog.absent.contains(fallback),
            "the catalog's absent text for {name} names {fallback}"
        );
    }
}

#[test]
fn starmap_toml_gives_every_variable_the_type_that_matches_how_the_code_reads_it() {
    let vars = variables();
    for (name, expected) in TYPES {
        let table = vars.get(name).expect("declared");
        assert_eq!(
            table.get("type").map(String::as_str),
            Some(expected),
            "the type of {name}"
        );
    }
}

#[test]
fn starmap_toml_marks_every_variable_optional_inherited_and_shown() {
    for (name, table) in variables() {
        assert_eq!(text(&table, "unset"), "optional", "unset of {name}");
        assert_eq!(text(&table, "source"), "inherited", "source of {name}");
        assert_eq!(text(&table, "show"), "shown", "show of {name}");
    }
}

#[test]
fn starmap_toml_effect_of_the_switches_says_that_any_other_value_turns_them_on() {
    let vars = variables();
    for name in ["DEADBAND_HELD", "DEADBAND_BYPASS"] {
        let effect = text(vars.get(name).expect("declared"), "effect");
        assert!(effect.contains("Any other value"), "{name}: {effect}");
    }
}

#[test]
fn starmap_toml_says_that_only_the_daemon_makes_the_fallback_directory() {
    let vars = variables();
    let effect = text(vars.get("XDG_RUNTIME_DIR").expect("declared"), "effect");
    assert!(effect.contains("the daemon makes"), "{effect}");
}

#[test]
fn mxv_toml_declares_the_daemon_socket_and_pull_request_lane_tasks() {
    let file = sections("mxv.toml");
    let daemon = file
        .get("processes.deadband")
        .expect("mxv.toml declares processes.deadband");
    assert_eq!(
        daemon.get("argv").map(String::as_str),
        Some(r#"["target/debug/deadband", "daemon"]"#)
    );
    assert_eq!(
        daemon.get("build").map(String::as_str),
        Some(r#"["cargo", "build", "--locked", "--bin", "deadband"]"#)
    );
    assert_eq!(
        daemon.get("env").map(String::as_str),
        Some(r#"{ DEADBAND_SOCKET = "target/deadband.sock" }"#)
    );
    assert_eq!(
        daemon.get("ready").map(String::as_str),
        Some(r#"{ log = "the daemon listens on", timeout_seconds = 30 }"#)
    );

    let provide = file
        .get("provides.deadband-socket")
        .expect("mxv.toml provides deadband-socket");
    assert_eq!(text(provide, "kind"), "socket");
    assert_eq!(text(provide, "unit"), "deadband");
    assert_eq!(text(provide, "path"), "target/deadband.sock");

    let lane = lane();
    for name in ["fmt", "clippy", "test", "doctest"] {
        let task = file
            .get(&format!("tasks.{name}"))
            .unwrap_or_else(|| panic!("missing tasks.{name}"));
        let argv = task.get("argv").expect("task sets argv");
        let words: Vec<&str> = argv
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(|word| unquote(word.trim()))
            .collect();
        let command = words.join(" ");
        assert!(
            lane.iter().any(|line| line.trim() == command),
            "AGENTS.md lists no lane command `{command}` for the task {name}"
        );
    }
}
