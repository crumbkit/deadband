//! The commands `deadband run`, `deadband daemon` and `deadband top`, which
//! print no result on standard output.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use crumbkit::{Code, Failure, Field, Recovery, Run, Sink};

use super::{DaemonArgs, Machine, RunArgs};
use crate::admission::{self, Asked};
use crate::daemon::{Unbound, note};
use crate::job::{self, CommandLine};
use crate::probe::Probe;
use crate::serve;

/// The code of a program given to `run` that was found but could not start.
pub const JOB_NOT_STARTED: Code = Code::from_spelling("deadband::job::not_started");

/// The code of a program given to `run` that was not found.
pub const JOB_NOT_FOUND: Code = Code::from_spelling("deadband::job::not_found");

/// A command given to `run` that could not start.
#[derive(Debug)]
pub struct NotStarted {
    /// The command's program.
    pub program: OsString,
    /// The error of the start.
    pub error: io::Error,
}

impl fmt::Display for NotStarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "deadband could not start {}: {}",
            Path::new(&self.program).display(),
            self.error
        )
    }
}

impl std::error::Error for NotStarted {}

impl Failure for NotStarted {
    fn code(&self) -> Code<'_> {
        if self.error.kind() == io::ErrorKind::NotFound {
            JOB_NOT_FOUND
        } else {
            JOB_NOT_STARTED
        }
    }

    fn recovery(&self) -> Recovery {
        Recovery::hint("name a program on PATH that this user may run after `--`")
    }

    fn fields(&self) -> Vec<Field<'_>> {
        vec![Field::new("program", self.program.to_string_lossy())]
    }
}

/// The end of the line that says why a job waits.
const SKIP: &str = "; stop it with Ctrl-C and run it again with --now before `--` to skip the wait";

/// Runs `deadband run`: asks the daemon to admit the job, runs it with its
/// threads in the parallelism variables at nice 5, tells the daemon it
/// ended, and returns its exit code.
///
/// When the daemon cannot be asked, the job starts at once and the log
/// says why in one line. With `--now` the job starts at once too, and the
/// daemon is told that it runs. A job inside a granted job, or one that asks
/// to bypass, starts at once without asking.
pub(super) fn run<O: Write, W: Write, P>(
    sink: &mut Sink<O, W>,
    output: &mut Run,
    machine: &Machine<P>,
    args: RunArgs,
) -> u8 {
    // clap requires a command, so this refusal guards only a caller that
    // builds `RunArgs` itself.
    let Some(line) = CommandLine::from_words(args.command) else {
        let refused = Err(io::ErrorKind::InvalidInput.into());
        return finish(sink, output, OsString::new(), refused);
    };
    let program = line.program.clone();
    let label = args.label.unwrap_or_else(|| {
        Path::new(&program)
            .file_name()
            .unwrap_or(program.as_os_str())
            .to_string_lossy()
            .into_owned()
    });
    let words: Vec<_> = std::iter::once(&line.program)
        .chain(&line.args)
        .map(|word| word.to_string_lossy())
        .collect();
    let command = words.join(" ");
    let asked = Asked {
        socket: &machine.socket,
        environment: &machine.environment,
        cores: machine.cores,
        label: &label,
        command: &command,
        workspace: None,
    };
    let mut notify = |line: &str| note(&machine.log, format_args!("{line}"));
    let admitted = if args.now {
        admission::start_now(&asked, &mut notify)
    } else if args.try_only {
        match admission::admit_try(&asked, &mut notify) {
            Ok(admitted) => admitted,
            Err(held) => {
                let why = held.map_or_else(
                    || "there is no headroom right now".to_owned(),
                    |hold| format!("{hold}"),
                );
                notify(&format!("the job cannot start now because {why}"));
                return super::EXIT_BUSY;
            }
        }
    } else {
        admission::admit_saying(&asked, SKIP, &mut notify)
    };
    admitted.lower_priority(&mut notify);
    let ended = job::run(&line, admitted.variables());
    match &ended {
        Ok(status) => admitted.end_status(*status),
        Err(_) => admitted.end(None),
    }
    finish(sink, output, program, ended)
}

/// Returns the exit code of a job that `ended`, or prints why `program`
/// could not start and returns that failure's exit code.
fn finish<O: Write, W: Write>(
    sink: &mut Sink<O, W>,
    output: &mut Run,
    program: OsString,
    ended: io::Result<std::process::ExitStatus>,
) -> u8 {
    match ended {
        Ok(status) => job::exit_code(status),
        Err(error) => {
            let failure = NotStarted { program, error };
            output.print_failure(sink, &failure);
            output.failure_exit(failure.code())
        }
    }
}

/// Runs `deadband daemon`: listens on the machine's socket and admits jobs
/// until accepting a connection fails, which it prints as a failure.
///
/// A daemon that another daemon already serves the socket for prints the
/// refusal and exits with 0, so a service manager leaves it stopped. Every
/// other reason to stop exits nonzero.
pub(super) fn daemon<O: Write, W: Write, P: Probe + Clone + Send + 'static>(
    sink: &mut Sink<O, W>,
    output: &mut Run,
    machine: &Machine<P>,
    args: &DaemonArgs,
) -> u8 {
    let failure = serve::run_daemon(machine, args.max_jobs);
    output.print_failure(sink, &failure);
    if matches!(failure, Unbound::Running { .. }) {
        return 0;
    }
    output.failure_exit(failure.code())
}

/// Runs `deadband top` until the person quits, or prints why it could not.
#[cfg(feature = "tui")]
pub(super) fn top<O: Write, W: Write, P: Probe>(
    sink: &mut Sink<O, W>,
    output: &mut Run,
    machine: &Machine<P>,
) -> u8 {
    match crate::tui::run(machine, output.is_json()) {
        Ok(code) => code,
        Err(failure) => {
            output.print_failure(sink, &failure);
            output.failure_exit(failure.code())
        }
    }
}
