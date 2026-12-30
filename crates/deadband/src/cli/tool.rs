//! deadband's tool record and exit codes.

use crumbkit::Tool;
use crumbkit::commands::COMMANDS_LIST;
use crumbkit::completion::{COMPLETION_CHECK, COMPLETION_INSTALL, COMPLETION_PRINT};
use crumbkit::help::{Effects, Example, FileFormat, Goal, Group, Help, Leaf};
use crumbkit::schemas::{SCHEMAS_LIST, SCHEMAS_SHOW};
use crumbkit::tool::{Exit, Failures};
use crumbkit_usage::{SELF_FIGURES_LIST, SELF_RUNS_EXPORT, SELF_RUNS_LIST};

use super::SkillsCommand;
use super::commands::{JOB_NOT_FOUND, JOB_NOT_STARTED, JOB_STUCK, JOB_UNREADABLE};
use super::service::{
    SERVICE_INSTALL, SERVICE_LAUNCHCTL_FAILED, SERVICE_LOCKED, SERVICE_PLIST_UNREADABLE,
    SERVICE_UNINSTALL, SERVICE_UNLOCATED, SERVICE_UNSUPPORTED, SERVICE_WRITE_FAILED,
};
use super::status::STATUS;
use crate::daemon::{SOCKET_DIRECTORY, SOCKET_UNUSABLE};
use crate::probe::{MACHINE_UNREADABLE, MACHINE_UNSUPPORTED};
use crate::reclaim::CONFIG;
#[cfg(feature = "tui")]
use crate::tui::{EXIT_INTERRUPTED, TOP_NOT_A_TERMINAL, TOP_TERMINAL_FAILED};

/// The exit code of a run that could not read the machine.
pub const EXIT_MACHINE: u8 = 3;

/// The exit code of a daemon that could not listen on its socket.
pub const EXIT_DAEMON: u8 = 4;

/// The exit code of a `deadband top` that has no terminal or lost it.
#[cfg(feature = "tui")]
pub const EXIT_TOP: u8 = 5;

/// The exit code of a `deadband service` command that could not install or
/// uninstall the launchd agent.
pub const EXIT_SERVICE: u8 = 6;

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
                    Goal::new("Start the daemon at login", &["service"]),
                    Goal::new("Explore the commands", &["commands", "schemas"]),
                    Goal::new("Review how deadband is used", &["self"]),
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
                Leaf::new(&["service", "install"])
                    .examples(&[
                        Example::new(
                            &[],
                            "Install the launchd agent that runs the daemon at login",
                        ),
                        Example::new(&["--dry-run"], "Print the plist and the launchctl steps"),
                    ])
                    .effects(Effects::additive().idempotent())
                    .document(SERVICE_INSTALL),
                Leaf::new(&["service", "uninstall"])
                    .examples(&[Example::new(
                        &["--yes"],
                        "Unload the launchd agent and delete its plist without asking",
                    )])
                    .effects(Effects::destructive().idempotent())
                    .document(SERVICE_UNINSTALL),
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
                        "List the documents deadband prints and its config file format",
                    )])
                    .document(SCHEMAS_LIST)
                    .effects(Effects::read_only()),
                Leaf::new(&["schemas", "show"])
                    .examples(&[Example::new(
                        &["deadband/config/v1"],
                        "Print the JSON Schema of the daemon's config file",
                    )])
                    .document(SCHEMAS_SHOW)
                    .effects(Effects::read_only()),
                crumbkit_usage::self_usage_leaf!(
                    &["self", "usage"],
                    "deadband",
                    "DEADBAND_USAGE_LOG"
                )
                .examples(&[
                    Example::new(&[], "Report the findings of the last 7 days"),
                    Example::new(&["--since", "1d"], "Report the findings of the last day"),
                ]),
                Leaf::new(&["self", "figures", "list"])
                    .examples(&[
                        Example::new(&[], "Print the figures of each command over the last 7 days"),
                        Example::new(
                            &["--log", "usage.jsonl"],
                            "Print the figures of the commands in a copy of the usage log",
                        ),
                    ])
                    .effects(Effects::read_only())
                    .document(SELF_FIGURES_LIST),
                Leaf::new(&["self", "runs", "list"])
                    .examples(&[
                        Example::new(&[], "Print each run of the last 7 days, grouped by session"),
                        Example::new(&["--since", "1d", "--all"], "Print every run of the last day"),
                    ])
                    .effects(Effects::read_only())
                    .document(SELF_RUNS_LIST),
                Leaf::new(&["self", "runs", "export"])
                    .examples(&[
                        Example::new(&["--json"], "Print every line of the usage log as JSON"),
                        Example::new(
                            &["--json", "--after", "00f067aa0ba902b7"],
                            "Print the records after the last run that an earlier export printed",
                        ),
                    ])
                    .effects(Effects::read_only())
                    .stream(SELF_RUNS_EXPORT),
                SkillsCommand::install_leaf(&["skills", "install"]),
                SkillsCommand::check_leaf(&["skills", "check"]),
                SkillsCommand::print_leaf(&["skills", "print"]),
                Leaf::new(&["completion", "install"])
                    .examples(&[
                        Example::new(&["--shell", "fish"], "Install deadband's completion for fish"),
                        Example::new(
                            &["--shell", "zsh", "--force"],
                            "Install it for zsh, replacing a file or a link that install did not write",
                        ),
                    ])
                    .effects(Effects::additive().idempotent())
                    .document(COMPLETION_INSTALL),
                Leaf::new(&["completion", "check"])
                    .examples(&[Example::new(
                        &["--shell", "zsh"],
                        "Report zsh's completion file when it is missing or differs",
                    )])
                    .effects(Effects::read_only())
                    .document(COMPLETION_CHECK),
                Leaf::new(&["completion", "print"])
                    .examples(&[Example::new(
                        &["--shell", "fish"],
                        "Print the registration script for fish",
                    )])
                    .effects(Effects::read_only())
                    .document(COMPLETION_PRINT),
            ])
            .file_formats(&[FileFormat::new(CONFIG)]),
    )
    .failures(
        Failures::new().exits(&[
            // `status` exits with crumbkit's default failure code for these.
            Exit::new(
                1,
                "`status` lists a stuck job (`deadband::job::stuck`), or the daemon could not read the jobs' processes (`deadband::job::unreadable`).",
            )
            .commands(&[&["status"]])
            .failures(&[JOB_STUCK, JOB_UNREADABLE]),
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
                EXIT_SERVICE,
                "deadband could not install or uninstall its launchd agent.",
            )
            .commands(&[&["service", "install"], &["service", "uninstall"]])
            .failures(&[
                SERVICE_UNSUPPORTED,
                SERVICE_UNLOCATED,
                SERVICE_PLIST_UNREADABLE,
                SERVICE_WRITE_FAILED,
                SERVICE_LAUNCHCTL_FAILED,
                SERVICE_LOCKED,
            ]),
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
