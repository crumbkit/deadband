//! The daemon as one call that another program can make.
//!
//! [`run_daemon`] does what `deadband daemon` does before it prints a
//! failure. A program that embeds deadband builds a [`Machine`] as the
//! `deadband` binary's `main.rs` does: its probe, the socket path from
//! [`socket::path`](crate::socket::path), a log, the number of cores and
//! the [`Environment`](crate::environment::Environment) it read once.

use std::num::NonZeroUsize;

use crate::cli::Machine;
use crate::daemon::{self, Settings, Unbound, note};
use crate::probe::Probe;

/// Runs the daemon: listens on the machine's socket and admits jobs until
/// accepting a connection fails with an error that retrying cannot fix, the
/// socket file or lock file is gone or replaced, or the sampler panics, then
/// returns why it stopped. A failure that can pass, such as too many open
/// files, is logged and retried.
///
/// `max_jobs` is the most jobs that run at once; `None` takes a quarter of
/// the logical cores, rounded up, and at least 1. The call binds the socket,
/// writes the "listens on" line to the machine's log, and then serves until
/// it fails. A socket that another daemon answers on, or that cannot be
/// made, returns at once with the reason as an [`Unbound`].
///
/// The call has two effects on the whole process. It raises the soft limit
/// on open files. While it binds, it sets the umask to clear every group
/// and other permission bit, so the socket and its lock file are private to
/// the user, and then restores the earlier umask; a file that another
/// thread of the process creates during that moment gets the stricter mode.
///
/// The daemon is no longer sound once `run_daemon` returns. Its connection
/// threads keep running and can still grant a waiting client from the last
/// machine reading, because the sampler has stopped, and a second daemon
/// can bind the socket. A program must end its process at that point, as
/// the `deadband` binary does.
pub fn run_daemon<P: Probe + Clone + Send + 'static>(
    machine: &Machine<P>,
    max_jobs: Option<NonZeroUsize>,
) -> Unbound {
    let max_jobs = max_jobs.unwrap_or_else(|| daemon::default_max_jobs(machine.cores));
    daemon::raise_descriptor_limit();
    if let Some(directory) = &machine.socket_directory
        && let Err(unbound) = daemon::private_directory(directory)
    {
        return unbound;
    }
    match daemon::bind(&machine.socket) {
        Ok(bound) => {
            note(
                &machine.log,
                format_args!(
                    "the daemon listens on {} and runs at most {max_jobs} jobs at once",
                    machine.socket.display()
                ),
            );
            let settings = Settings::new(max_jobs, machine.cores, machine.environment.home.clone());
            let error = daemon::serve(&bound, machine.probe.clone(), settings, &machine.log);
            Unbound::Stopped {
                path: machine.socket.clone(),
                error,
            }
        }
        Err(unbound) => unbound,
    }
}
