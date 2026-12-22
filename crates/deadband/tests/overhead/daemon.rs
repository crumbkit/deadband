//! Starts the daemon that the benchmark measures, on its own socket with
//! its own configuration and state directories, and stops it.

#![expect(
    clippy::disallowed_methods,
    reason = "BASE-50: the benchmark keeps the daemon's log behind a lock, which crates/deadband/src/lock.rs cannot lend to a test crate"
)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
#[expect(
    clippy::disallowed_types,
    reason = "the benchmark holds the daemon it started, to stop it when it ends"
)]
use std::process::Child;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How long the daemon has to say that it listens.
const LISTENS_WITHIN: Duration = Duration::from_secs(10);

/// The variables that the environment of the benchmark's caller may set
/// and that change what `deadband run` does.
const CALLER_VARIABLES: [&str; 7] = [
    "DEADBAND_HELD",
    "DEADBAND_BYPASS",
    "CARGO_BUILD_JOBS",
    "NEXTEST_TEST_THREADS",
    "RUST_TEST_THREADS",
    "CMAKE_BUILD_PARALLEL_LEVEL",
    "MAKEFLAGS",
];

/// A directory in the temporary directory that only this benchmark uses,
/// which holds the daemon's socket, configuration and state. Dropping it
/// removes the directory and everything in it.
#[derive(Debug)]
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    /// Makes the directory, with an empty configuration directory and an
    /// empty state directory in it.
    pub(crate) fn new() -> Self {
        let root = std::env::temp_dir().join(format!("db-ov-{}", std::process::id()));
        for directory in ["config", "state"] {
            std::fs::create_dir_all(root.join(directory))
                .unwrap_or_else(|error| panic!("{} cannot be made: {error}", root.display()));
        }
        Self(root)
    }

    /// Returns the path of the daemon's socket.
    pub(crate) fn socket(&self) -> PathBuf {
        self.0.join("d.sock")
    }

    /// Returns the path of the control's socket.
    pub(crate) fn echo(&self) -> PathBuf {
        self.0.join("echo.sock")
    }

    /// Returns a command that runs `program` with `args` against the
    /// daemon of this directory, without the variables of
    /// [`CALLER_VARIABLES`], with its standard streams closed.
    pub(crate) fn command(&self, program: &Path, args: &[&str]) -> Command {
        #[expect(
            clippy::disallowed_methods,
            reason = "the benchmark runs the built binary, as a person would"
        )]
        let mut command = Command::new(program);
        command
            .args(args)
            .env("DEADBAND_SOCKET", self.socket())
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for name in CALLER_VARIABLES {
            command.env_remove(name);
        }
        command
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The daemon that the benchmark started. Dropping it stops the daemon.
#[expect(
    clippy::disallowed_types,
    reason = "the benchmark holds the daemon it started, to stop it when it ends"
)]
#[derive(Debug)]
pub(crate) struct Daemon {
    /// The daemon's process.
    child: Child,
    /// What the daemon logged after its first line, which a thread reads
    /// so the daemon never waits on a full pipe.
    log: Arc<Mutex<String>>,
}

impl Daemon {
    /// Starts `deadband daemon --max-jobs 64` on the socket of `scratch`,
    /// and waits until it says it listens.
    ///
    /// # Panics
    ///
    /// Panics with the daemon's first line when it does not say it listens
    /// within [`LISTENS_WITHIN`].
    pub(crate) fn start(scratch: &Scratch) -> Self {
        let mut command = scratch.command(
            Path::new(env!("CARGO_BIN_EXE_deadband")),
            &["daemon", "--max-jobs", "64"],
        );
        #[expect(
            clippy::disallowed_methods,
            reason = "the benchmark runs the built binary, as a person would"
        )]
        let mut child = command
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("the daemon did not start: {error}"));
        let stderr = child.stderr.take().unwrap_or_else(|| panic!("piped"));
        let log = Arc::new(Mutex::new(String::new()));
        let (first, listening) = mpsc::channel();
        let rest = Arc::clone(&log);
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stderr).lines();
            let _ = first.send(lines.next());
            for line in lines.map_while(Result::ok) {
                let mut log = rest.lock().unwrap_or_else(PoisonError::into_inner);
                log.push_str(&line);
                log.push('\n');
            }
        });
        let daemon = Self { child, log };
        match listening.recv_timeout(LISTENS_WITHIN) {
            Ok(Some(Ok(line))) if line.contains("listens on") => daemon,
            other => panic!(
                "the daemon did not say it listens within {LISTENS_WITHIN:?}: {other:?}, log {:?}",
                daemon.logged()
            ),
        }
    }

    /// Returns the daemon's process ID.
    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Returns what the daemon has logged after its first line.
    pub(crate) fn logged(&self) -> String {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
