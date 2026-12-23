//! The commands that read deadband's own usage log back: `deadband self
//! usage`, `deadband self figures list`, `deadband self runs list` and
//! `deadband self runs export`. crumbkit-usage writes the log, one line per
//! run, and these commands are its own, mounted at the paths that its
//! readers ask for (crumbkit's KIT-USE-2).

use std::io::Write;
use std::process::ExitCode;

use clap::Subcommand;
use crumbkit::{Run, Sink};
use crumbkit_usage::{
    SELF_FIGURES_LIST, SELF_RUNS_LIST, SELF_USAGE, SelfFigures, SelfRuns, SelfRunsExport, SelfUsage,
};

use super::TOOL;

/// The commands of `deadband self`.
#[derive(Debug, Subcommand)]
pub enum SelfCommand {
    /// Report the patterns in deadband's usage log where callers waste
    /// effort.
    Usage(SelfUsage),
    /// Work with the figures of each command in deadband's usage log.
    Figures {
        /// What to do with the figures.
        #[command(subcommand)]
        command: FiguresCommand,
    },
    /// Work with each run in deadband's usage log.
    Runs {
        /// What to do with the runs.
        #[command(subcommand)]
        command: RunsCommand,
    },
}

/// The commands of `deadband self figures`.
#[derive(Debug, Subcommand)]
pub enum FiguresCommand {
    /// List the figures of each command in deadband's usage log.
    List(SelfFigures),
}

/// The commands of `deadband self runs`.
#[derive(Debug, Subcommand)]
pub enum RunsCommand {
    /// List each run in deadband's usage log, grouped by session.
    List(SelfRuns),
    /// Print the records of deadband's usage log after a run, oldest
    /// first.
    Export(SelfRunsExport),
}

impl SelfCommand {
    /// Returns the arguments of `deadband self runs export`, which prints
    /// to standard output and so runs before the other commands are
    /// dispatched, or `None` for any other command.
    pub(super) const fn export(&self) -> Option<&SelfRunsExport> {
        match self {
            Self::Runs {
                command: RunsCommand::Export(args),
            } => Some(args),
            Self::Usage(_)
            | Self::Figures { .. }
            | Self::Runs {
                command: RunsCommand::List(_),
            } => None,
        }
    }
}

/// Runs `deadband self runs export`, which streams the log to standard
/// output: crumbkit-usage prints the export only there.
pub(super) fn export(output: Run, args: &SelfRunsExport) -> ExitCode {
    crumbkit_usage::export(output, args)
}

/// Runs a command of `deadband self` and prints the result to `sink`.
///
/// `self runs export` prints to standard output in place of `sink`, as
/// [`export`] says, and gives 0 when the export succeeded and 1 otherwise.
/// [`super::run`] runs it before this function, so only a caller of
/// [`super::run_to`] reaches that arm.
pub(super) fn run<O: Write, W: Write>(
    sink: &mut Sink<O, W>,
    mut output: Run,
    command: &SelfCommand,
) -> u8 {
    match command {
        SelfCommand::Usage(args) => {
            let result =
                Ok::<_, crumbkit::Error>(crumbkit_usage::findings(&mut output, &TOOL, args));
            crumbkit::finish_to(sink, output, SELF_USAGE, result)
        }
        SelfCommand::Figures {
            command: FiguresCommand::List(args),
        } => {
            let result =
                Ok::<_, crumbkit::Error>(crumbkit_usage::figures(&mut output, &TOOL, args));
            crumbkit::finish_to(sink, output, SELF_FIGURES_LIST, result)
        }
        SelfCommand::Runs {
            command: RunsCommand::List(args),
        } => {
            let result = Ok::<_, crumbkit::Error>(crumbkit_usage::runs(&mut output, &TOOL, args));
            crumbkit::finish_to(sink, output, SELF_RUNS_LIST, result)
        }
        SelfCommand::Runs {
            command: RunsCommand::Export(args),
        } => u8::from(export(output, args) != ExitCode::SUCCESS),
    }
}
