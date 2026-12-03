//! Decides each measure of the benchmark from its attempts, with no daemon,
//! so unit tests check every case.
//!
//! An attempt at idle CPU, the daemon's answer or the client's start-up is
//! quiet when the echo control, taken just before it and again just after
//! it, had a p95 under [`QUIET_CONTROL_US`] both times. The load average
//! decides nothing: GitHub's macOS runners report a 1-minute load of about
//! ten per logical core when idle, while the control shows directly
//! whether the machine answered a socket at once. The first quiet attempt
//! decides a measure. A measure with no quiet attempt passes as not
//! measured, because a slow machine says nothing about the daemon.
//! Resident memory does not depend on load, so its first attempt always
//! decides it.
//!
//! The 5 ms limit covers the daemon's answer only. Client start-up has no
//! limit: the benchmark prints its p95 as reported only and never fails on
//! it, until a later decision gives start-up a limit of its own.

#[cfg(test)]
mod tests;

/// The attempts each measure that the control decides gets. The first
/// quiet one decides it.
pub(crate) const ATTEMPTS: usize = 3;

/// The control's p95, in microseconds, at and above which an attempt is
/// not quiet.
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
    /// in microseconds. It has no limit, so it is reported only.
    Startup,
}

impl Measure {
    /// Returns the limit in the measure's unit, or `None` for a measure
    /// that is reported only. A value at or over the limit fails.
    pub(crate) const fn limit(self) -> Option<u64> {
        match self {
            // 1% of one core.
            Self::IdleCpu => Some(10_000),
            // 50 MB.
            Self::Memory => Some(50_000_000),
            // 5 ms.
            Self::Answer => Some(5_000),
            Self::Startup => None,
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
            Self::IdleCpu | Self::Answer | Self::Startup => {
                [attempt.control_before_us, attempt.control_after_us]
                    .iter()
                    .all(|control| control.is_some_and(|control| control < QUIET_CONTROL_US))
            }
        }
    }

    /// Returns the line that the benchmark prints for `verdict`.
    pub(crate) fn line(self, verdict: &Verdict) -> String {
        let name = self.name();
        let limit = self.limit().map_or_else(
            || "no limit".to_owned(),
            |limit| format!("limit {}", self.amount(limit)),
        );
        match *verdict {
            Verdict::Inside {
                value,
                attempt,
                control_us,
                load,
            } => format!(
                "{name}: {}, {limit}, attempt {attempt}, {}: inside",
                self.amount(value),
                conditions(control_us, load)
            ),
            Verdict::Over {
                value,
                attempt,
                control_us,
                load,
            } => format!(
                "{name}: {}, {limit}, attempt {attempt}, {}: over the limit",
                self.amount(value),
                conditions(control_us, load)
            ),
            Verdict::Reported {
                value,
                attempt,
                control_us,
                load,
            } => format!(
                "{name}: {}, {limit}, attempt {attempt}, {}: reported only",
                self.amount(value),
                conditions(control_us, load)
            ),
            Verdict::NotMeasured { control_us, load } => {
                format!("{name}: not measured: {}", conditions(control_us, load))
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

/// Writes the control and the load of an attempt for a person to read.
fn conditions(control_us: Option<u64>, load: f64) -> String {
    let control = control_us.map_or_else(|| "not taken".to_owned(), millis);
    format!("control p95 {control}, load {load:.2} per core")
}

/// Writes `micros` microseconds as milliseconds with three decimals.
pub(crate) fn millis(micros: u64) -> String {
    format!("{}.{:03} ms", micros / 1_000, micros % 1_000)
}

/// One attempt at a measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Attempt {
    /// The 1-minute load average per logical core at the attempt's start,
    /// which the benchmark prints and which decides nothing.
    pub(crate) load: f64,
    /// The control's p95 in microseconds just before the attempt, or
    /// `None` when the attempt took no control.
    pub(crate) control_before_us: Option<u64>,
    /// The control's p95 in microseconds just after the attempt, or `None`
    /// when the attempt took no control.
    pub(crate) control_after_us: Option<u64>,
    /// The value measured, or `None` when there were no samples.
    pub(crate) value: Option<u64>,
}

impl Attempt {
    /// Returns the slower of the two controls, or `None` when the attempt
    /// took neither.
    fn control(&self) -> Option<u64> {
        self.control_before_us.max(self.control_after_us)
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
        /// The slower control of the attempt, in microseconds.
        control_us: Option<u64>,
        /// The load per core at the attempt's start.
        load: f64,
    },
    /// A quiet attempt measured a value at or over the limit.
    Over {
        /// The value measured.
        value: u64,
        /// The attempt's number, from 1.
        attempt: usize,
        /// The slower control of the attempt, in microseconds.
        control_us: Option<u64>,
        /// The load per core at the attempt's start.
        load: f64,
    },
    /// A quiet attempt measured a value for a measure with no limit.
    Reported {
        /// The value measured.
        value: u64,
        /// The attempt's number, from 1.
        attempt: usize,
        /// The slower control of the attempt, in microseconds.
        control_us: Option<u64>,
        /// The load per core at the attempt's start.
        load: f64,
    },
    /// No attempt was quiet.
    NotMeasured {
        /// The slower control of the last attempt, in microseconds.
        control_us: Option<u64>,
        /// The load per core at the last attempt's start.
        load: f64,
    },
}

impl Verdict {
    /// Returns whether the benchmark passes this measure.
    pub(crate) const fn passes(&self) -> bool {
        !matches!(self, Self::Over { .. })
    }
}

/// Takes up to [`ATTEMPTS`] attempts at `measure` with `attempt`, calling
/// `wait` between one attempt and the next, and stops at the first quiet
/// one. It returns the attempts in the order they ran.
pub(crate) fn attempts(
    measure: Measure,
    mut attempt: impl FnMut() -> Attempt,
    mut wait: impl FnMut(),
) -> Vec<Attempt> {
    let mut taken = Vec::with_capacity(ATTEMPTS);
    loop {
        let next = attempt();
        taken.push(next);
        if measure.is_quiet(&next) || taken.len() == ATTEMPTS {
            return taken;
        }
        wait();
    }
}

/// Decides `measure` from its `attempts`, in the order they ran.
pub(crate) fn decide(measure: Measure, attempts: &[Attempt]) -> Verdict {
    let decided = attempts.iter().zip(1..).find_map(|(taken, attempt)| {
        let value = taken.value.filter(|_| measure.is_quiet(taken))?;
        Some((value, attempt, taken))
    });
    if let Some((value, attempt, taken)) = decided {
        let (control_us, load) = (taken.control(), taken.load);
        let Some(limit) = measure.limit() else {
            return Verdict::Reported {
                value,
                attempt,
                control_us,
                load,
            };
        };
        return if value >= limit {
            Verdict::Over {
                value,
                attempt,
                control_us,
                load,
            }
        } else {
            Verdict::Inside {
                value,
                attempt,
                control_us,
                load,
            }
        };
    }
    let last = attempts.last();
    Verdict::NotMeasured {
        control_us: last.and_then(Attempt::control),
        load: last.map_or(0.0, |attempt| attempt.load),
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
