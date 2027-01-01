//! The `deadband` binary, which runs the command that the deadband library
//! holds against the machine it runs on.

use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;

use deadband::cli::Machine;

/// Reads the environment once (BASE-6), runs the command and returns its
/// exit code, so destructors run before the process ends (BASE-7).
fn main() -> ExitCode {
    // A shell's completion request ends the run here, before the run reads
    // anything else. deadband parses against `Cli::command()`, so completion
    // offers what parsing accepts.
    if let Some(code) = crumbkit::complete(<deadband::cli::Cli as clap::CommandFactory>::command) {
        return code;
    }
    // The guard writes this run's line to deadband's usage log when `main`
    // returns, after deadband's output is flushed. The line records the
    // run's shape and never a value the caller typed, such as the words
    // after `deadband run --`. `start_under` takes no signal, because while
    // its job runs `deadband run` passes each signal it receives on to the
    // job, waits for the job and returns the job's status from `main`, and
    // the guard then writes the line. A signal at any other time, such as
    // while `run` waits to be admitted, takes its default action and leaves
    // no line, so the function that writes an interrupted line is not kept.
    let _log = crumbkit_usage::start_under(|_write| {});
    #[expect(
        clippy::disallowed_methods,
        reason = "the entry point reads the environment once, for the variables that deadband::socket::VARIABLES lists"
    )]
    let socket = deadband::socket::path_in_user_directory(
        |name| std::env::var_os(name),
        deadband::probe::user_temp_dir,
    );
    #[expect(
        clippy::disallowed_methods,
        reason = "the entry point reads the environment once, for the variables that deadband::socket::VARIABLES lists"
    )]
    let socket_directory =
        deadband::socket::owned_directory(|name| std::env::var_os(name), &socket);
    #[expect(
        clippy::disallowed_methods,
        reason = "the entry point reads the environment and the working directory once, for the variables that deadband::environment::VARIABLES lists"
    )]
    let environment = deadband::environment::Environment::read(
        |name| std::env::var_os(name),
        std::env::current_dir().ok(),
    );
    #[expect(
        clippy::disallowed_methods,
        reason = "the daemon's log and the line that says why `run` starts a job at once go to standard error, which crumbkit's Sink does not lend out"
    )]
    let stderr = std::io::stderr();
    deadband::cli::run(&Machine {
        probe: deadband::probe::System,
        socket,
        socket_directory,
        log: Arc::new(Mutex::new(stderr)),
        cores: thread::available_parallelism().ok(),
        environment,
    })
}
