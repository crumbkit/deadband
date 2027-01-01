//! End-to-end test that a command reached through the binary prints what
//! the same command prints through `deadband::cli::run_to`, and that the
//! library exposes `deadband::NAME`.

use std::num::NonZeroUsize;
use std::process::Command;
use std::sync::{Arc, Mutex};

use crumbkit::Sink;
use deadband::cli::{Machine, run_to};
use deadband::environment::Environment;
use deadband::probe::System;

#[test]
fn the_library_names_itself_deadband() {
    assert_eq!(deadband::NAME, "deadband");
}

#[test]
fn schemas_list_prints_the_same_document_through_run_and_run_to() {
    let args = ["schemas", "list", "--json"];
    let directory = std::env::temp_dir().join(format!("db-dispatch-{}", std::process::id()));
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
    command
        .args(args)
        .env_clear()
        .env("HOME", &directory)
        .env("DEADBAND_SOCKET", directory.join("db.sock"));
    let binary = command.output().expect("the binary starts");

    let machine = Machine {
        probe: System,
        socket: directory.join("db.sock"),
        socket_directory: None,
        log: Arc::new(Mutex::new(Vec::new())),
        cores: NonZeroUsize::new(4),
        environment: Environment::default(),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_to(
        &mut Sink::new(&mut out, &mut err),
        &machine,
        std::iter::once("deadband").chain(args),
    );

    assert_eq!(binary.status.code(), Some(0), "{binary:?}");
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
    assert_eq!(
        String::from_utf8_lossy(&binary.stdout),
        String::from_utf8_lossy(&out)
    );
}
