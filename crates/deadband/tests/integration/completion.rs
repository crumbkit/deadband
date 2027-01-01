//! End-to-end tests of `deadband completion print` and shell completion
//! requests. Each test runs the built binary with `HOME` and XDG directories
//! set to a temporary directory of its own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An empty temporary home. Dropping it removes the directory.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("db-compl-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the home is writable");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn deadband(home: &Home, args: &[&str], extra: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
    command
        .args(args)
        .current_dir(home.path())
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("DEADBAND_SOCKET", home.path().join("db.sock"));
    for (name, value) in extra {
        command.env(name, value);
    }
    command.output().expect("the binary starts")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn completion_print_writes_a_fish_registration_that_runs_deadband() {
    let home = Home::new("print");

    let output = deadband(&home, &["completion", "print", "--shell", "fish"], &[]);

    assert!(output.status.success());
    let script = stdout(&output);
    assert!(script.contains("COMPLETE=fish"), "{script}");
    assert!(script.contains("deadband"), "{script}");
    assert!(!home.path().join("config/fish").exists());
}

#[test]
fn the_complete_variable_makes_deadband_print_a_fish_registration() {
    let home = Home::new("request");

    let output = deadband(&home, &[], &[("COMPLETE", "fish")]);

    assert!(output.status.success());
    let script = stdout(&output);
    assert!(script.contains("complete"), "{script}");
    assert!(script.contains("COMPLETE=fish"), "{script}");
}
