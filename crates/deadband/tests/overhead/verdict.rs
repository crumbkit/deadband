//! Decides each measure of the benchmark from its attempts, with no daemon,
//! so unit tests check every case.
//!
//! An attempt is quiet when the machine's 1-minute load average per logical
//! core is at most [`QUIET_LOAD`] at its start and at its end, and, for the
//! two timed measures, when the control's p95 is under [`QUIET_CONTROL_US`].
//! The first quiet attempt decides a measure. A measure with no quiet
//! attempt passes as not measured, because a loaded machine says nothing
//! about the daemon. Resident memory does not depend on load, so its first
//! attempt always decides it.

#[cfg(test)]
mod tests;

/// The highest 1-minute load average per logical core at which an attempt
/// is quiet.
pub(crate) const QUIET_LOAD: f64 = 1.0;

/// The control's p95, in microseconds, at and above which a timed attempt
/// is loaded.
pub(crate) const QUIET_CONTROL_US: u64 = 1_000;

/// One thing the benchmark measures, each with its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Measure {
    /// The idle daemon's CPU share, in parts per million of one core.
    IdleCpu,
    /// The daemon's largest resident memory reading, in bytes.
    Memory,
    /// The p95 of the daemon's answer to a new connection's `Ask`, in
    /// microseconds.
    Answer,
    /// The p95 of the time `deadband run` adds to a job that does nothing,
    /// in microseconds.
    Startup,
}

impl Measure {
    /// Returns the limit in the measure's unit. A value at or over the
    /// limit fails.
    pub(crate) const fn limit(self) -> u64 {
        match self {
            // 1% of one core.
            Self::IdleCpu => 10_000,
            // 50 MB.
            Self::Memory => 50_000_000,
            // 5 ms.
            Self::Answer | Self::Startup => 5_000,
        }
    }

    /// Returns the measure's name in the benchmark's output.
    const fn name(self) -> &'static str {
        match self {
            Self::IdleCpu => "idle CPU",
            Self::Memory => "peak resident memory",
            Self::Answer => "daemon answer p95",
            Self::Startup => "client start-up p95",
        }
    }

    /// Returns whether `attempt` may decide this measure.
    pub(crate) fn is_quiet(self, attempt: &Attempt) -> bool {
        if attempt.value.is_none() {
            return false;
        }
        match self {
            Self::Memory => true,
            Self::IdleCpu => attempt.unloaded(),
            Self::Answer | Self::Startup => {
                attempt.unloaded()
                    && attempt
                        .control_p95_us
                        .is_some_and(|control| control < QUIET_CONTROL_US)
            }
        }
    }

    /// Returns the line that the benchmark prints for `verdict`.
    pub(crate) fn line(self, verdict: &Verdict) -> String {
        let name = self.name();
        let limit = self.amount(self.limit());
        match *verdict {
            Verdict::Inside {
                value,
                attempt,
                load,
            } => format!(
                "{name}: {}, limit {limit}, attempt {attempt}, load {load:.2} per core: inside",
                self.amount(value)
            ),
            Verdict::Over {
                value,
                attempt,
                load,
            } => format!(
                "{name}: {}, limit {limit}, attempt {attempt}, load {load:.2} per core: over the limit",
                self.amount(value)
            ),
            Verdict::NotMeasured {
                load,
                control_p95_us,
            } => {
                let control = control_p95_us.map_or_else(|| "not taken".to_owned(), millis);
                format!("{name}: not measured: load {load:.2} per core, control p95 {control}")
            }
        }
    }

    /// Writes `value` in the measure's unit for a person to read. The
    /// figures are cut, not rounded.
    fn amount(self, value: u64) -> String {
        match self {
            Self::IdleCpu => format!("{}.{:03}% of one core", value / 10_000, value % 10_000 / 10),
            Self::Memory => format!("{}.{} MB", value / 1_000_000, value % 1_000_000 / 100_000),
            Self::Answer | Self::Startup => millis(value),
        }
    }
}

/// Writes `micros` microseconds as milliseconds with three decimals.
pub(crate) fn millis(micros: u64) -> String {
    format!("{}.{:03} ms", micros / 1_000, micros % 1_000)
}

/// One attempt at a measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Attempt {
    /// The 1-minute load average per logical core at the attempt's start.
    pub(crate) load_start: f64,
    /// The 1-minute load average per logical core at the attempt's end.
    pub(crate) load_end: f64,
    /// The control's p95 in microseconds, or `None` when the attempt took
    /// no control.
    pub(crate) control_p95_us: Option<u64>,
    /// The value measured, or `None` when the machine was loaded at the
    /// attempt's start and the benchmark measured nothing.
    pub(crate) value: Option<u64>,
}

impl Attempt {
    /// Returns whether the load per core was at most [`QUIET_LOAD`] at
    /// both ends of the attempt.
    fn unloaded(&self) -> bool {
        self.load_start <= QUIET_LOAD && self.load_end <= QUIET_LOAD
    }

    /// Returns the higher of the two loads.
    const fn load(&self) -> f64 {
        self.load_start.max(self.load_end)
    }
}

/// What the benchmark decides for one measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Verdict {
    /// A quiet attempt measured a value under the limit.
    Inside {
        /// The value measured.
        value: u64,
        /// The attempt's number, from 1.
        attempt: usize,
        /// The higher load per core of the attempt.
        load: f64,
    },
    /// A quiet attempt measured a value at or over the limit.
    Over {
        /// The value measured.
        value: u64,
        /// The attempt's number, from 1.
        attempt: usize,
        /// The higher load per core of the attempt.
        load: f64,
    },
    /// No attempt was quiet.
    NotMeasured {
        /// The higher load per core of the last attempt.
        load: f64,
        /// The last attempt's control p95 in microseconds, if it took one.
        control_p95_us: Option<u64>,
    },
}

impl Verdict {
    /// Returns whether the benchmark passes this measure.
    pub(crate) const fn passes(&self) -> bool {
        !matches!(self, Self::Over { .. })
    }
}

/// Decides `measure` from its `attempts`, in the order they ran.
pub(crate) fn decide(measure: Measure, attempts: &[Attempt]) -> Verdict {
    let decided = attempts.iter().zip(1..).find_map(|(taken, attempt)| {
        let value = taken.value.filter(|_| measure.is_quiet(taken))?;
        Some((value, attempt, taken.load()))
    });
    if let Some((value, attempt, load)) = decided {
        return if value >= measure.limit() {
            Verdict::Over {
                value,
                attempt,
                load,
            }
        } else {
            Verdict::Inside {
                value,
                attempt,
                load,
            }
        };
    }
    let last = attempts.last();
    Verdict::NotMeasured {
        load: last.map_or(0.0, Attempt::load),
        control_p95_us: last.and_then(|attempt| attempt.control_p95_us),
    }
}

/// Returns the nearest-rank 95th percentile of `samples`, which it sorts:
/// the sample at rank ceil(0.95 n), counted from 1. It returns `None` when
/// there are no samples.
pub(crate) fn p95(samples: &mut [u64]) -> Option<u64> {
    samples.sort_unstable();
    let rank = samples.len().saturating_mul(95).div_ceil(100);
    samples.get(rank.checked_sub(1)?).copied()
}
