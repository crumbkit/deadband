//! Tests of the rule that names a job by its workspace and its label, finds
//! a workspace marker, and extracts a short command.

use super::{WORKSPACE_MARKER, name, short_command, shows_label, workspace_of};
use crate::protocol::{Label, Short};
use crate::testing::TestHome;

/// Returns the name of a job in `workspace`, labelled `label`, whose short
/// command is `short`.
fn named(workspace: Option<&str>, label: &str, short: Option<&str>) -> String {
    name(
        workspace.map(Label::new).as_ref(),
        &Label::new(label),
        short.map(Short::new).as_ref(),
    )
}

#[test]
fn a_label_that_equals_the_workspace_is_left_out() {
    assert!(!shows_label(
        Some("reading-list"),
        "reading-list",
        Some("cargo build")
    ));
    assert_eq!(
        named(Some("reading-list"), "reading-list", Some("cargo build")),
        "reading-list"
    );
}

#[test]
fn a_label_that_differs_from_the_workspace_and_the_command_shows_after_the_workspace() {
    assert!(shows_label(
        Some("triage"),
        "api-tests",
        Some("cargo nextest run")
    ));
    assert_eq!(
        named(Some("triage"), "api-tests", Some("cargo nextest run")),
        "triage · api-tests"
    );
}

#[test]
fn a_label_that_equals_the_first_word_of_the_short_command_is_left_out() {
    assert!(!shows_label(
        Some("board-sync"),
        "cargo",
        Some("cargo test")
    ));
    assert_eq!(
        named(Some("board-sync"), "cargo", Some("cargo test")),
        "board-sync"
    );
}

#[test]
fn a_label_that_only_starts_with_the_first_word_shows() {
    assert!(shows_label(Some("triage"), "car", Some("cargo test")));
}

#[test]
fn with_no_workspace_the_name_is_the_label_even_when_the_job_column_leaves_it_out() {
    assert!(!shows_label(None, "tool", Some("tool")));
    assert_eq!(named(None, "tool", Some("tool")), "tool");
    assert!(shows_label(None, "crumbkit-docs", Some("cargo doc")));
    assert_eq!(
        named(None, "crumbkit-docs", Some("cargo doc")),
        "crumbkit-docs"
    );
}

#[test]
fn with_no_short_command_the_label_shows() {
    assert!(shows_label(Some("triage"), "script", Some("")));
    assert!(shows_label(None, "build", None));
    assert_eq!(named(Some("triage"), "script", Some("")), "triage · script");
    assert_eq!(named(None, "build", None), "build");
}

#[test]
fn a_label_that_equals_the_workspace_is_named_once_even_with_no_short_command() {
    assert_eq!(named(Some("triage"), "triage", Some("")), "triage");
}

#[test]
fn short_command_keeps_only_the_plain_program_name_and_skips_env_assignments() {
    assert_eq!(short_command("/usr/bin/cargo test --workspace"), "cargo");
    assert_eq!(short_command("env RUST_LOG=debug cargo nextest"), "cargo");
    assert_eq!(
        short_command("./wait-for-stack.sh secret"),
        "wait-for-stack.sh"
    );
    assert_eq!(short_command("./Deploy.sh"), "");
    assert_eq!(short_command(""), "");
}

#[test]
fn workspace_of_finds_the_nearest_directory_with_a_regular_marker_file() {
    let home = TestHome::new();
    let ws = home.join("triage");
    let nested = ws.join("crates/api");
    std::fs::create_dir_all(&nested).expect("the directory is made");
    std::fs::write(ws.join(WORKSPACE_MARKER), "").expect("the marker writes");
    assert_eq!(workspace_of(&nested), Some(Label::new("triage")));
    assert_eq!(workspace_of(std::path::Path::new("relative/path")), None);
}

#[test]
fn workspace_of_ignores_a_directory_named_like_the_marker() {
    let home = TestHome::new();
    let ws = home.join("triage");
    std::fs::create_dir_all(ws.join(WORKSPACE_MARKER)).expect("the directory is made");
    assert_eq!(workspace_of(&ws), None);
}
