//! deadband's tool record and exit codes.

use crumbkit::Tool;
use crumbkit::commands::COMMANDS_LIST;
use crumbkit::completion::COMPLETION_PRINT;
use crumbkit::help::{Effects, Example, Goal, Group, Help, Leaf};
use crumbkit::schemas::{SCHEMAS_LIST, SCHEMAS_SHOW};
use crumbkit::tool::{Exit, Failures};

use super::SkillsCommand;
use super::commands::{JOB_NOT_FOUND, JOB_NOT_STARTED};
use super::status::STATUS;
use crate::daemon::{SOCKET_DIRECTORY, SOCKET_UNUSABLE};
use crate::probe::{MACHINE_UNREADABLE, MACHINE_UNSUPPORTED};
#[cfg(feature = "tui")]
use crate::tui::{EXIT_INTERRUPTED, TOP_NOT_A_TERMINAL, TOP_TERMINAL_FAILED};

/// The exit code of a run that could not read the machine.
pub const EXIT_MACHINE: u8 = 3;

/// The exit code of a daemon that could not listen on its socket.
pub const EXIT_DAEMON: u8 = 4;

/// The exit code of a `deadband top` that has no terminal or lost it.
#[cfg(feature = "tui")]
pub const EXIT_TOP: u8 = 5;

/// The exit code of a `deadband run --try` that could not start right now
/// because the daemon held it (`EX_TEMPFAIL`).
pub const EXIT_BUSY: u8 = 75;

/// The exit code of a `deadband run` whose program was found but could not
/// start, as `env` and `timeout` report it.
pub const EXIT_NOT_STARTED: u8 = 126;

/// The exit code of a `deadband run` whose program was not found, as `env`
/// and `timeout` report it.
pub const EXIT_NOT_FOUND: u8 = 127;

/// deadband's tool record: the examples, effects and document of each
/// command, and the exit codes with the failures that produce them.
pub const TOOL: Tool = Tool::new()
    .help(
        Help::new()
            .groups(&[Group::new(
                &[],
                &[
                    Goal::new("Run a heavy job when the machine has room", &["run"]),
                    Goal::new("See the machine and its jobs", &["status", "top"]),
                    Goal::new("Admit jobs", &["daemon"]),
                    Goal::new("Explore the commands", &["commands", "schemas"]),
                    Goal::new("Install deadband's skill", &["skills"]),
                    Goal::new("Set up shell completion", &["completion"]),
                ],
            )
            .compact()])
            .leaves(&[
                Leaf::new(&["status"])
                    .examples(&[
                        Example::new(
                            &[],
                            "Print the machine's load, free disk space, memory pressure and swap",
                        ),
                        Example::new(&["--json"], "Print the same sample as a JSON document"),
                    ])
                    .effects(Effects::read_only())
                    .document(STATUS),
                Leaf::new(&["run"])
                    .examples(&[
                        Example::new(
                            &["--label", "tests", "--", "cargo", "test"],
                            "Run cargo test once the daemon admits it",
                        ),
                        Example::new(
                            &["--now", "--", "cargo", "test"],
                            "Run cargo test at once, without the wait",
                        ),
                        Example::new(
                            &["--try", "--", "cargo", "test"],
                            "Run cargo test now if headroom allows, or exit 75 without waiting",
                        ),
                    ])
                    .effects(Effects::additive().all_or_none().open_world())
                    .passes_on_exit("the job")
                    .prints_no_result(),
                Leaf::new(&["daemon"])
                    .examples(&[Example::new(
                        &["--max-jobs", "2"],
                        "Admit jobs while at most 2 run at once",
                    )])
                    .effects(Effects::additive())
                    .prints_no_result(),
                #[cfg(feature = "tui")]
                Leaf::new(&["top"])
                    .examples(&[Example::new(
                        &[],
                        "Show the last ten minutes of jobs in the terminal",
                    )])
                    .effects(Effects::read_only())
                    .prints_no_result(),
                Leaf::new(&["commands", "list"])
                    .examples(&[
                        Example::new(&[], "List every command with its arguments"),
                        Example::new(&["run"], "List only `deadband run` and its arguments"),
                    ])
                    .document(COMMANDS_LIST)
                    .effects(Effects::read_only()),
                Leaf::new(&["schemas", "list"])
                    .examples(&[Example::new(
                        &[],
                        "List the JSON documents deadband prints",
                    )])
                    .document(SCHEMAS_LIST)
                    .effects(Effects::read_only()),
                Leaf::new(&["schemas", "show"])
                    .examples(&[Example::new(
                        &["deadband/status/v2"],
                        "Print the JSON Schema of `deadband status --json`",
                    )])
                    .document(SCHEMAS_SHOW)
                    .effects(Effects::read_only()),
                SkillsCommand::install_leaf(&["skills", "install"]),
                SkillsCommand::check_leaf(&["skills", "check"]),
                SkillsCommand::print_leaf(&["skills", "print"]),
                Leaf::new(&["completion", "print"])
                    .examples(&[Example::new(
                        &["--shell", "fish"],
                        "Print the registration script for fish",
                    )])
                    .effects(Effects::read_only())
                    .document(COMPLETION_PRINT),
            ]),
    )
    .failures(
        Failures::new().exits(&[
            Exit::new(EXIT_MACHINE, "deadband could not read the machine.")
                .commands(&[&["status"]])
                .failures(&[MACHINE_UNREADABLE, MACHINE_UNSUPPORTED]),
            Exit::new(
                EXIT_DAEMON,
                "the daemon could not listen on its socket. When another daemon already serves the socket, `deadband daemon` exits 0 with `deadband::daemon::running`.",
            )
            .commands(&[&["daemon"]])
            .failures(&[SOCKET_UNUSABLE, SOCKET_DIRECTORY]),
            Exit::new(
                EXIT_BUSY,
                "`run --try` could not start the job right now because the daemon held it.",
            )
            .commands(&[&["run"]]),
            Exit::new(
                EXIT_NOT_STARTED,
                "the program given to `run` was found but could not start.",
            )
            .commands(&[&["run"]])
            .failures(&[JOB_NOT_STARTED]),
            Exit::new(EXIT_NOT_FOUND, "the program given to `run` was not found.")
                .commands(&[&["run"]])
                .failures(&[JOB_NOT_FOUND]),
            #[cfg(feature = "tui")]
            Exit::new(EXIT_TOP, "`top` has no terminal to draw on, or lost it.")
                .commands(&[&["top"]])
                .failures(&[TOP_NOT_A_TERMINAL, TOP_TERMINAL_FAILED]),
            #[cfg(feature = "tui")]
            Exit::new(EXIT_INTERRUPTED, "the person pressed Ctrl-C in `top`.")
                .commands(&[&["top"]]),
        ]),
    );
