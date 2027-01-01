//! How the daemon admits jobs, and its default limit.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

use super::{FIRST_LINE_WITHIN, SAMPLE_EVERY};

/// How the daemon admits jobs.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The most jobs that run at once.
    pub max_jobs: NonZeroUsize,
    /// The number of logical cores, or `None` when it is unknown.
    pub cores: Option<NonZeroUsize>,
    /// The home directory, whose disk the daemon reads, or `None` when it
    /// is unknown and the disk holds no job.
    pub home: Option<PathBuf>,
    /// How often the daemon samples the probe.
    pub sample_every: Duration,
    /// How long the daemon waits for a new connection's first line.
    pub first_line_within: Duration,
}

impl Settings {
    /// Returns the settings with `max_jobs`, `cores` and `home`, the
    /// default sampling interval, [`SAMPLE_EVERY`], and the default wait
    /// for a first line, [`FIRST_LINE_WITHIN`].
    #[must_use]
    pub const fn new(
        max_jobs: NonZeroUsize,
        cores: Option<NonZeroUsize>,
        home: Option<PathBuf>,
    ) -> Self {
        Self {
            max_jobs,
            cores,
            home,
            sample_every: SAMPLE_EVERY,
            first_line_within: FIRST_LINE_WITHIN,
        }
    }
}

/// Returns the default maximum number of jobs: a quarter of the logical
/// cores that `cores` gives, rounded up, and at least 1. With 14 cores it
/// is 4 jobs of 3 threads each.
#[must_use]
pub fn default_max_jobs(cores: Option<NonZeroUsize>) -> NonZeroUsize {
    let quarter = cores.map_or(1, |cores| cores.get().div_ceil(4));
    NonZeroUsize::new(quarter).unwrap_or(NonZeroUsize::MIN)
}
