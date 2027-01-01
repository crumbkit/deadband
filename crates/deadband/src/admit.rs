//! Decides whether a waiting job starts now, how many threads it gets, and
//! holds the FIFO queue of waiting jobs and the list of running ones.
//!
//! [`admits`] is the whole admission rule, and [`Queue`] applies it to the
//! waiting jobs in the order they arrived. Neither reads the machine or the
//! clock, so the tests check every case directly.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use crate::probe::{Disk, Pressure};

mod hold;
mod ids;
#[cfg(test)]
mod tests;

pub use self::hold::Hold;
pub use self::ids::{JobId, Threads};

/// The bytes in a gibibyte.
pub const GIB: u64 = 1024 * 1024 * 1024;

/// A job waits while the disk has less free space than this, in bytes.
pub const DISK_CRITICAL_BYTES: u64 = 20 * GIB;

/// A job waits while the disk's free space is less than this percentage of
/// the disk.
pub const DISK_CRITICAL_PERCENT: u64 = 3;

/// The smallest total disk size, in bytes, at which graduated absolute-GiB
/// slot caps apply. Smaller disks still enforce the critical floor without
/// throttling slots above it.
pub const DISK_GRADUATED_MIN_TOTAL_BYTES: u64 = 200 * GIB;

/// Graduated free-space tiers on disks of at least
/// [`DISK_GRADUATED_MIN_TOTAL_BYTES`]: each `(below_bytes, cap)` caps
/// concurrent jobs at `cap` while free space is below `below_bytes`.
pub const DISK_HEADROOM_TIERS: [(u64, usize); 3] = [(35 * GIB, 1), (50 * GIB, 2), (65 * GIB, 3)];

/// How long a started job counts towards the load. The 1-minute load
/// average takes about this long to show a new job, so until then the rule
/// adds the job's threads to the load it reads.
pub const RECENT: Duration = Duration::from_secs(60);

/// What the daemon last read of the machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// The kernel's memory pressure level.
    pub pressure: Pressure,
    /// The 1-minute load average.
    pub load_1m: f64,
    /// The space of the disk that holds the home directory, or `None` when
    /// it could not be read.
    pub disk: Option<Disk>,
}

/// The limits that the daemon admits jobs within.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most jobs that run at once.
    pub max_jobs: NonZeroUsize,
    /// The number of logical cores, or `None` when it is unknown.
    pub cores: Option<NonZeroUsize>,
}

impl Limits {
    /// Returns the threads a job gets: the cores divided by the most jobs,
    /// and at least 1.
    #[must_use]
    pub fn parallelism(&self) -> Threads {
        let cores = self.cores.map_or(1, NonZeroUsize::get);
        Threads::new((cores / self.max_jobs).max(1))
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

/// The running jobs that the rule weighs for one waiting job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Running {
    /// How many jobs run.
    pub all: usize,
    /// The threads of the running jobs that started in the last [`RECENT`].
    pub recent_threads: usize,
}

/// Reports whether one more job starts now, or why it waits.
///
/// `reading` is what the daemon last read of the machine, or `None` when
/// the probe could not read it. `running` counts the jobs that run now.
///
/// A job waits while `max_jobs` jobs run, even when the probe failed. A job
/// waits while free disk is under [`DISK_CRITICAL_BYTES`] or
/// [`DISK_CRITICAL_PERCENT`], even when nothing runs. On disks of at least
/// [`DISK_GRADUATED_MIN_TOTAL_BYTES`], free space below the tiers of
/// [`DISK_HEADROOM_TIERS`] caps concurrent jobs smoothly before hitting the
/// critical floor. Otherwise a job starts when nothing runs, so one job
/// never waits forever, and when the probe failed, so a broken probe never
/// holds work back. Past that, a job waits while memory pressure is above
/// normal, or while the load plus the threads of the jobs started in the
/// last [`RECENT`] reaches the cores. An unreadable disk or an unknown core
/// count holds nothing.
///
/// # Errors
///
/// Returns the [`Hold`] that keeps the job waiting.
pub fn admits(reading: Option<&Reading>, running: &Running, limits: &Limits) -> Result<(), Hold> {
    let max_jobs = limits.max_jobs.get();
    if running.all >= max_jobs {
        return Err(Hold::Full { max_jobs });
    }
    if let Some(disk) = reading.and_then(|reading| reading.disk)
        && let Some(cap) = disk_slot_cap(&disk)
    {
        if cap == 0 {
            return Err(Hold::Disk {
                free_bytes: disk.free_bytes,
                total_bytes: disk.total_bytes,
                cap: None,
            });
        }
        if running.all >= cap {
            return Err(Hold::Disk {
                free_bytes: disk.free_bytes,
                total_bytes: disk.total_bytes,
                cap: Some(cap),
            });
        }
    }
    let Some(reading) = reading.filter(|_| running.all > 0) else {
        return Ok(());
    };
    if reading.pressure != Pressure::Normal {
        return Err(Hold::Memory {
            pressure: reading.pressure,
        });
    }
    if let Some(cores) = limits.cores {
        #[expect(
            clippy::cast_precision_loss,
            reason = "thread and core counts are far below 2^52, so the conversion is exact"
        )]
        let (projected, cores_f) = (
            reading.load_1m + running.recent_threads as f64,
            cores.get() as f64,
        );
        if projected >= cores_f {
            return Err(Hold::Load {
                projected,
                cores: cores.get(),
            });
        }
    }
    Ok(())
}

/// Reports whether `disk` has less free space than
/// [`DISK_CRITICAL_BYTES`] or [`DISK_CRITICAL_PERCENT`] of the disk.
#[must_use]
pub fn disk_critical(disk: &Disk) -> bool {
    disk.free_bytes < DISK_CRITICAL_BYTES || disk.free_percent() < DISK_CRITICAL_PERCENT
}

/// Returns the maximum number of concurrent jobs that `disk`'s free space
/// allows, or `None` when the disk imposes no cap below `max_jobs`.
///
/// Returns `Some(0)` when [`disk_critical`] holds. On disks of at least
/// [`DISK_GRADUATED_MIN_TOTAL_BYTES`], steps down across
/// [`DISK_HEADROOM_TIERS`]: `< 35 GiB` caps at 1 slot, `< 50 GiB` at 2,
/// `< 65 GiB` at 3, and `>= 65 GiB` imposes no cap.
#[must_use]
pub fn disk_slot_cap(disk: &Disk) -> Option<usize> {
    if disk_critical(disk) {
        return Some(0);
    }
    if disk.total_bytes < DISK_GRADUATED_MIN_TOTAL_BYTES {
        return None;
    }
    for (threshold, cap) in DISK_HEADROOM_TIERS {
        if disk.free_bytes < threshold {
            return Some(cap);
        }
    }
    None
}

/// The waiting jobs in the order they arrived, and the running jobs.
#[derive(Debug)]
pub struct Queue<J> {
    /// The number the next job receives.
    next: JobId,
    /// The jobs that wait, the oldest first.
    waiting: VecDeque<(JobId, J)>,
    /// The jobs that run, in the order they started.
    running: Vec<Started<J>>,
    /// Why the first waiting job did not start at the last admission.
    held: Option<Hold>,
}

impl<J> Default for Queue<J> {
    fn default() -> Self {
        Self {
            next: JobId::default(),
            waiting: VecDeque::new(),
            running: Vec::new(),
            held: None,
        }
    }
}

/// A running job, with what the load projection needs to know of it.
#[derive(Debug)]
struct Started<J> {
    /// The job's number.
    id: JobId,
    /// The job.
    job: J,
    /// When the job started.
    at: Instant,
    /// The job's threads.
    threads: Threads,
}

impl<J> Queue<J> {
    /// Adds `job` to the end of the waiting queue and returns its number.
    pub fn push(&mut self, job: J) -> JobId {
        let id = self.next.take();
        self.waiting.push_back((id, job));
        id
    }

    /// Adds `job` as a job that starts now at `at` without waiting (used by
    /// `deadband run --now`), and returns its number. The job counts at most
    /// the threads of one grant, whatever `threads` claims, and it runs even
    /// past `max_jobs`.
    pub fn start_now(&mut self, job: J, threads: Threads, at: Instant, limits: &Limits) -> JobId {
        let id = self.next.take();
        let threads = threads.min(limits.parallelism());
        self.running.push(Started {
            id,
            job,
            at,
            threads,
        });
        id
    }

    /// Returns the running job count and recent thread sum at `now`.
    fn running_state(&self, now: Instant) -> Running {
        let recent_threads = self
            .running
            .iter()
            .filter(|each| now.saturating_duration_since(each.at) < RECENT)
            .map(|each| each.threads.get())
            .sum();
        Running {
            all: self.running.len(),
            recent_threads,
        }
    }

    /// Starts `job` immediately at `now` when no job waits ahead of it and
    /// [`admits`] allows one more job, returning its number and threads.
    /// Otherwise leaves the queue unchanged and returns why it could not
    /// start.
    ///
    /// # Errors
    ///
    /// Returns the [`Hold`] that kept `job` from starting.
    pub fn try_start(
        &mut self,
        job: J,
        reading: Option<&Reading>,
        limits: &Limits,
        now: Instant,
    ) -> Result<(JobId, Threads), Hold> {
        let running = self.running_state(now);
        if !self.waiting.is_empty() {
            let hold = self.held.unwrap_or_else(|| {
                admits(reading, &running, limits)
                    .err()
                    .unwrap_or(Hold::Full {
                        max_jobs: limits.max_jobs.get(),
                    })
            });
            return Err(hold);
        }
        admits(reading, &running, limits)?;
        let id = self.next.take();
        let threads = limits.parallelism();
        self.running.push(Started {
            id,
            job,
            at: now,
            threads,
        });
        Ok((id, threads))
    }

    /// Starts waiting jobs in arrival order while [`admits`] lets one more
    /// start at `now`, and returns the number of each job it started with
    /// its threads.
    pub fn admit(
        &mut self,
        reading: Option<&Reading>,
        limits: &Limits,
        now: Instant,
    ) -> Vec<(JobId, Threads)> {
        self.held = None;
        let mut started = Vec::new();
        while !self.waiting.is_empty() {
            let running = self.running_state(now);
            if let Err(hold) = admits(reading, &running, limits) {
                self.held = Some(hold);
                break;
            }
            if let Some((id, job)) = self.waiting.pop_front() {
                let threads = limits.parallelism();
                self.running.push(Started {
                    id,
                    job,
                    at: now,
                    threads,
                });
                started.push((id, threads));
            }
        }
        started
    }

    /// Returns why the first waiting job did not start at the last
    /// admission, or `None` when no job waited then.
    #[must_use]
    pub const fn held(&self) -> Option<Hold> {
        self.held
    }

    /// Removes the job numbered `id`, whether it waits or runs, and returns
    /// it with when it started and its threads, which are `None` for a job
    /// that still waited. Returns `None` when the queue does not hold it.
    pub fn remove(&mut self, id: JobId) -> Option<(J, Option<(Instant, Threads)>)> {
        if let Some(index) = self.waiting.iter().position(|(each, _)| *each == id) {
            return self.waiting.remove(index).map(|(_, job)| (job, None));
        }
        let index = self.running.iter().position(|each| each.id == id)?;
        let started = self.running.remove(index);
        Some((started.job, Some((started.at, started.threads))))
    }

    /// Returns the running job numbered `id`.
    #[must_use]
    pub fn running_job(&self, id: JobId) -> Option<&J> {
        self.running
            .iter()
            .find(|each| each.id == id)
            .map(|each| &each.job)
    }

    /// Returns how many jobs start before the waiting job numbered `id`, or
    /// `None` when that job does not wait.
    #[must_use]
    pub fn ahead_of(&self, id: JobId) -> Option<usize> {
        self.waiting.iter().position(|(each, _)| *each == id)
    }

    /// Returns the waiting jobs in arrival order, each with its number.
    pub fn waiting_numbered(&self) -> impl Iterator<Item = &(JobId, J)> {
        self.waiting.iter()
    }

    /// Returns the running jobs in the order they started.
    pub fn running(&self) -> impl Iterator<Item = &J> {
        self.running.iter().map(|each| &each.job)
    }

    /// Returns the running jobs in the order they started, each with its
    /// number and when it started.
    pub fn running_since(&self) -> impl Iterator<Item = (JobId, &J, Instant)> {
        self.running
            .iter()
            .map(|each| (each.id, &each.job, each.at))
    }

    /// Returns the waiting jobs in the order they start, oldest first.
    pub fn waiting(&self) -> impl Iterator<Item = &J> {
        self.waiting.iter().map(|(_, job)| job)
    }
}
