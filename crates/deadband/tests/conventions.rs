//! Structural CLI convention tests for `deadband`, powered by `crumbkit-test`.

#![cfg(feature = "tui")]

use clap::CommandFactory as _;
use deadband::cli::{Cli, TOOL};

#[test]
fn cli_conventions_hold() {
    crumbkit_test::check_cli(&Cli::command(), &TOOL);
}

#[test]
fn embedded_skill_commands_parse() {
    crumbkit_test::check_skill(&Cli::command(), include_str!("../skill/SKILL.md"));
}
