//! Reads the machine's 1-minute load average, memory pressure level and swap
//! use, and the free space of a disk.
//!
//! The command and the daemon take any [`Probe`], and tests pass a fake one.
//! [`System`] reads the machine deadband runs on. On macOS it calls
//! `getloadavg` and `sysctlbyname` in the `macos` module, which is the only
//! module with unsafe code. [`user_temp_dir`] calls `confstr` there, and the
//! job module reads an inherited signal disposition through `sigaction`
//! there. On Linux it reads `/proc/loadavg`, `/proc/meminfo` and
//! `/proc/pressure/memory` in the safe `linux` module. Both the `sysctl` and
//! `linux` parsers run on every platform so the unit tests check them
//! everywhere.

use std::ffi::CStr;
use std::fmt;
use std::io;
use std::path::Path;

#[cfg(feature = "cli")]
use crumbkit::{Code, Failure, Recovery};
#[cfg(feature = "cli")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// The parsing of Linux procfs files runs on every platform, so the tests
// check it everywhere, but only the Linux reader calls it.
#[cfg_attr(
    all(not(target_os = "linux"), not(test)),
    expect(
        dead_code,
        reason = "only the Linux reader of the probe reads procfs files"
    )
)]
mod linux;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "crates/deadband/src/probe/macos.rs calls getloadavg, sysctlbyname, confstr, getpeereid and sigaction"
)]
mod macos;
// The parsing of the sysctl values runs on every platform, so the tests
// check it everywhere, but only the macOS reader calls it.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(
        dead_code,
        reason = "only the macOS reader of the probe reads sysctl values"
    )
)]
mod sysctl;
#[cfg(test)]
mod tests;

/// The code of a failure to read the machine on a platform that deadband
/// reads.
#[cfg(feature = "cli")]
pub const MACHINE_UNREADABLE: Code = Code::from_spelling("deadband::machine::unreadable");

/// The code of a failure to read the machine on a platform that deadband
/// does not read yet.
#[cfg(feature = "cli")]
pub const MACHINE_UNSUPPORTED: Code = Code::from_spelling("deadband::machine::unsupported");

/// Something that takes one sample of the machine.
pub trait Probe {
    /// Takes one sample of the machine.
    ///
    /// # Errors
    ///
    /// Returns [`Unreadable`] when a value cannot be read.
    fn sample(&self) -> Result<Sample, Unreadable>;

    /// Reads the free and total space of the disk that holds `path`.
    ///
    /// # Errors
    ///
    /// Returns the error of a reading that failed, such as a missing path.
    fn disk(&self, path: &Path) -> io::Result<Disk>;
}

/// Returns the per-user temporary directory that `getconf
/// DARWIN_USER_TEMP_DIR` prints, which is where the launchd daemon listens
/// whatever `TMPDIR` a caller has, or `None` when the system has no value.
#[cfg(target_os = "macos")]
#[must_use]
pub fn user_temp_dir() -> Option<std::path::PathBuf> {
    macos::user_temp_dir()
}

/// Returns the effective uid of the process on the other end of `stream`.
///
/// # Errors
///
/// Returns the error of `getpeereid`.
#[cfg(target_os = "macos")]
pub(crate) fn peer_uid(stream: &std::os::unix::net::UnixStream) -> io::Result<u32> {
    macos::peer_uid(stream)
}

/// Returns whether this process has `signal` set to ignored, which
/// `sigaction` reads without changing it, or `None` when the query fails.
#[cfg(all(target_os = "macos", feature = "cli"))]
pub(crate) fn signal_ignored(signal: std::ffi::c_int) -> Option<bool> {
    macos::signal_ignored(signal)
}

/// Returns `None`, because only macOS has a per-user directory apart from
/// `TMPDIR`.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub const fn user_temp_dir() -> Option<std::path::PathBuf> {
    None
}

/// The space of one disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "cli", derive(JsonSchema))]
pub struct Disk {
    /// The bytes that a user without special privileges may still write.
    pub free_bytes: u64,
    /// The bytes the disk holds in all.
    pub total_bytes: u64,
}

impl Disk {
    /// Returns the free space as a whole percentage of the disk, rounded
    /// down, or 100 for a disk that reports no size.
    #[must_use]
    pub fn free_percent(&self) -> u64 {
        self.free_bytes
            .saturating_mul(100)
            .checked_div(self.total_bytes)
            .unwrap_or(100)
    }
}

/// One sample of the machine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(feature = "cli", derive(JsonSchema))]
pub struct Sample {
    /// The 1-minute load average.
    pub load_1m: f64,
    /// The kernel's memory pressure level.
    pub memory_pressure: Pressure,
    /// The bytes of swap in use.
    pub swap_used_bytes: u64,
    /// The bytes of swap the machine has.
    pub swap_total_bytes: u64,
}

/// The kernel's memory pressure level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "cli", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    /// Memory is plentiful.
    Normal,
    /// The kernel is asking processes to free memory.
    Warn,
    /// The kernel's most severe pressure level.
    Critical,
}

impl Pressure {
    /// Returns the level's name: `normal`, `warn` or `critical`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Warn => "warn",
            Self::Critical => "critical",
        }
    }
}

impl fmt::Display for Pressure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The probe of the machine deadband runs on. It reads macOS and Linux, and
/// on any other platform every sample fails with [`Unreadable::Unsupported`].
#[derive(Debug, Clone, Copy)]
pub struct System;

impl Probe for System {
    #[cfg(target_os = "macos")]
    fn sample(&self) -> Result<Sample, Unreadable> {
        macos::sample()
    }

    #[cfg(target_os = "linux")]
    fn sample(&self) -> Result<Sample, Unreadable> {
        linux::sample()
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn sample(&self) -> Result<Sample, Unreadable> {
        Err(Unreadable::Unsupported)
    }

    fn disk(&self, path: &Path) -> io::Result<Disk> {
        let disk = rustix::fs::statvfs(path)?;
        Ok(Disk {
            free_bytes: disk.f_bavail.saturating_mul(disk.f_frsize),
            total_bytes: disk.f_blocks.saturating_mul(disk.f_frsize),
        })
    }
}

/// A reading of the machine that failed.
#[derive(Debug)]
#[cfg_attr(feature = "cli", derive(Failure))]
pub enum Unreadable {
    /// deadband does not read the machine on this platform yet.
    #[cfg_attr(
        feature = "cli",
        failure(
            code = MACHINE_UNSUPPORTED,
            no_next_step = "deadband has no probe for this platform yet"
        )
    )]
    Unsupported,
    /// `getloadavg` returned no 1-minute load average.
    #[cfg_attr(
        feature = "cli",
        failure(code = MACHINE_UNREADABLE, recovery = Recovery::Retry)
    )]
    Load,
    /// A `sysctlbyname` call failed.
    #[cfg_attr(
        feature = "cli",
        failure(
            code = MACHINE_UNREADABLE,
            recovery = Recovery::Retry,
            field(sysctl = name.to_string_lossy())
        )
    )]
    Sysctl {
        /// The sysctl's name.
        name: &'static CStr,
        /// The error the call set.
        error: io::Error,
    },
    /// A sysctl value had a form the probe does not know.
    #[cfg_attr(
        feature = "cli",
        failure(
            code = MACHINE_UNREADABLE,
            no_next_step = "this macOS gives the value in a form deadband does not know, so a retry reads the same form",
            field(sysctl = name.to_string_lossy())
        )
    )]
    Value {
        /// The sysctl's name.
        name: &'static CStr,
        /// What was wrong with the value.
        problem: String,
    },
    /// Reading a Linux procfs file failed.
    #[cfg_attr(
        feature = "cli",
        failure(
            code = MACHINE_UNREADABLE,
            recovery = Recovery::Retry,
            field(path = *path)
        )
    )]
    Proc {
        /// The procfs file's path.
        path: &'static str,
        /// The error of the read.
        error: io::Error,
    },
    /// A Linux procfs file had a form the probe does not know.
    #[cfg_attr(
        feature = "cli",
        failure(
            code = MACHINE_UNREADABLE,
            no_next_step = "this kernel gives the file in a form deadband does not know, so a retry reads the same form",
            field(path = *path)
        )
    )]
    ProcValue {
        /// The procfs file's path.
        path: &'static str,
        /// What was wrong with the file.
        problem: String,
    },
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("deadband reads the machine only on macOS and Linux"),
            Self::Load => f.write_str("deadband could not read the 1-minute load average"),
            Self::Sysctl { name, error } => write!(
                f,
                "deadband could not read the sysctl {}: {error}",
                name.to_string_lossy()
            ),
            Self::Value { name, problem } => write!(
                f,
                "deadband could not read the sysctl {}: {problem}",
                name.to_string_lossy()
            ),
            Self::Proc { path, error } => {
                write!(f, "deadband could not read {path}: {error}")
            }
            Self::ProcValue { path, problem } => {
                write!(f, "deadband could not parse {path}: {problem}")
            }
        }
    }
}

impl std::error::Error for Unreadable {}
