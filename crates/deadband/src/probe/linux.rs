//! The Linux procfs reader and its parsers, in safe code whose parsers run
//! and are tested on every platform.

#[cfg(target_os = "linux")]
use super::Sample;
use super::{Pressure, Unreadable};

/// The procfs file that holds the 1-minute, 5-minute and 15-minute load
/// averages.
pub(crate) const LOADAVG_PATH: &str = "/proc/loadavg";

/// The procfs file that holds kernel memory PSI (pressure stall information).
pub(crate) const PSI_MEMORY_PATH: &str = "/proc/pressure/memory";

/// The procfs file that holds memory and swap totals.
pub(crate) const MEMINFO_PATH: &str = "/proc/meminfo";

/// The PSI `some avg10` percentage at or above which memory pressure is
/// [`Pressure::Warn`].
const PSI_WARN_AVG10: f64 = 5.0;

/// The PSI `some avg10` percentage at or above which memory pressure is
/// [`Pressure::Critical`].
const PSI_CRITICAL_AVG10: f64 = 25.0;

/// The `MemAvailable` percentage of `MemTotal` below which the `/proc/meminfo`
/// fallback reports [`Pressure::Warn`].
const MEM_WARN_PERCENT: u128 = 12;

/// The `MemAvailable` percentage of `MemTotal` below which the `/proc/meminfo`
/// fallback reports [`Pressure::Critical`].
const MEM_CRITICAL_PERCENT: u128 = 5;

/// The bytes in a kibibyte, the unit `/proc/meminfo` reports as `kB`.
const KIB: u64 = 1024;

/// Memory and swap figures parsed from `/proc/meminfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemInfo {
    /// Total usable RAM in bytes (`MemTotal`).
    pub(crate) mem_total_bytes: u64,
    /// Estimated available RAM in bytes (`MemAvailable`), when present.
    pub(crate) mem_available_bytes: Option<u64>,
    /// Bytes of swap in use (`SwapTotal - SwapFree`).
    pub(crate) swap_used_bytes: u64,
    /// Total bytes of swap (`SwapTotal`).
    pub(crate) swap_total_bytes: u64,
}

impl MemInfo {
    /// Estimates memory pressure from `MemAvailable` and `MemTotal` when
    /// `/proc/pressure/memory` is unavailable.
    ///
    /// # Errors
    ///
    /// Returns [`Unreadable::ProcValue`] when `MemTotal` is zero or
    /// `MemAvailable` is absent.
    pub(crate) fn pressure(self) -> Result<Pressure, Unreadable> {
        if self.mem_total_bytes == 0 {
            return Err(proc_value(MEMINFO_PATH, "MemTotal is 0"));
        }
        let Some(available) = self.mem_available_bytes else {
            return Err(proc_value(MEMINFO_PATH, "MemAvailable is missing"));
        };
        let available = u128::from(available);
        let total = u128::from(self.mem_total_bytes);
        if available * 100 < total * MEM_CRITICAL_PERCENT {
            Ok(Pressure::Critical)
        } else if available * 100 < total * MEM_WARN_PERCENT {
            Ok(Pressure::Warn)
        } else {
            Ok(Pressure::Normal)
        }
    }
}

/// Resolves memory pressure from optional `/proc/pressure/memory` text,
/// falling back to `meminfo.pressure()` when PSI is absent or unparsable.
///
/// # Errors
///
/// Returns [`Unreadable::ProcValue`] when PSI is unavailable or unparsable
/// and `meminfo` lacks valid `MemTotal` or `MemAvailable`.
pub(crate) fn resolve_memory_pressure(
    psi: Option<&str>,
    meminfo: MemInfo,
) -> Result<Pressure, Unreadable> {
    psi.and_then(|text| parse_psi_memory(text).ok())
        .map_or_else(|| meminfo.pressure(), Ok)
}

/// Takes one sample of the Linux machine from `/proc/loadavg`, `/proc/meminfo`
/// and `/proc/pressure/memory`.
#[cfg(target_os = "linux")]
pub(super) fn sample() -> Result<Sample, Unreadable> {
    let load_1m = parse_loadavg(&read_proc(LOADAVG_PATH)?)?;
    let meminfo = parse_meminfo(&read_proc(MEMINFO_PATH)?)?;
    let psi = read_proc(PSI_MEMORY_PATH).ok();
    let memory_pressure = resolve_memory_pressure(psi.as_deref(), meminfo)?;
    Ok(Sample {
        load_1m,
        memory_pressure,
        swap_used_bytes: meminfo.swap_used_bytes,
        swap_total_bytes: meminfo.swap_total_bytes,
    })
}

/// Reads the procfs file at `path` through [`crate::files::read_to_string`].
#[cfg(target_os = "linux")]
fn read_proc(path: &'static str) -> Result<String, Unreadable> {
    crate::files::read_to_string(path).map_err(|error| Unreadable::Proc { path, error })
}

/// Parses the 1-minute load average from `/proc/loadavg`.
///
/// # Errors
///
/// Returns [`Unreadable::ProcValue`] when the first token is missing, not a
/// finite number, or negative.
pub(crate) fn parse_loadavg(text: &str) -> Result<f64, Unreadable> {
    let Some(first) = text.split_whitespace().next() else {
        return Err(proc_value(LOADAVG_PATH, "the file is empty"));
    };
    let load: f64 = first.parse().map_err(|_| {
        proc_value(
            LOADAVG_PATH,
            format!("the 1-minute load {first:?} is not a number"),
        )
    })?;
    if !load.is_finite() || load < 0.0 {
        return Err(proc_value(
            LOADAVG_PATH,
            format!("the 1-minute load {first:?} is out of range"),
        ));
    }
    Ok(load)
}

/// Parses memory pressure from `/proc/pressure/memory` using the `some`
/// line's `avg10` field: `>= 25.0` is [`Pressure::Critical`], `>= 5.0` is
/// [`Pressure::Warn`], and anything lower is [`Pressure::Normal`].
///
/// # Errors
///
/// Returns [`Unreadable::ProcValue`] when the `some` line or its `avg10=`
/// field is missing or not a finite non-negative number.
pub(crate) fn parse_psi_memory(text: &str) -> Result<Pressure, Unreadable> {
    let Some(some_line) = text
        .lines()
        .find(|line| line.split_whitespace().next() == Some("some"))
    else {
        return Err(proc_value(PSI_MEMORY_PATH, "the `some` line is missing"));
    };
    let Some(raw) = some_line
        .split_whitespace()
        .find_map(|token| token.strip_prefix("avg10="))
    else {
        return Err(proc_value(
            PSI_MEMORY_PATH,
            "the `avg10=` field is missing from the `some` line",
        ));
    };
    let avg10: f64 = raw.parse().map_err(|_| {
        proc_value(
            PSI_MEMORY_PATH,
            format!("the avg10 value {raw:?} is not a number"),
        )
    })?;
    if !avg10.is_finite() || avg10 < 0.0 {
        return Err(proc_value(
            PSI_MEMORY_PATH,
            format!("the avg10 value {raw:?} is out of range"),
        ));
    }
    if avg10 >= PSI_CRITICAL_AVG10 {
        Ok(Pressure::Critical)
    } else if avg10 >= PSI_WARN_AVG10 {
        Ok(Pressure::Warn)
    } else {
        Ok(Pressure::Normal)
    }
}

/// Parses `MemTotal`, `MemAvailable`, `SwapTotal` and `SwapFree` from
/// `/proc/meminfo`.
///
/// # Errors
///
/// Returns [`Unreadable::ProcValue`] when `MemTotal` is missing, when
/// `SwapTotal` is positive while `SwapFree` is missing, or when a matched
/// field's number or unit cannot be parsed.
pub(crate) fn parse_meminfo(text: &str) -> Result<MemInfo, Unreadable> {
    let mut mem_total = None;
    let mut mem_available = None;
    let mut swap_total = None;
    let mut swap_free = None;

    for line in text.lines() {
        if let Some(bytes) = parse_kib_field(line, "MemTotal:")? {
            mem_total = Some(bytes);
        } else if let Some(bytes) = parse_kib_field(line, "MemAvailable:")? {
            mem_available = Some(bytes);
        } else if let Some(bytes) = parse_kib_field(line, "SwapTotal:")? {
            swap_total = Some(bytes);
        } else if let Some(bytes) = parse_kib_field(line, "SwapFree:")? {
            swap_free = Some(bytes);
        }
    }

    let Some(mem_total_bytes) = mem_total else {
        return Err(proc_value(MEMINFO_PATH, "MemTotal is missing"));
    };
    let swap_total_bytes = swap_total.unwrap_or(0);
    let swap_used_bytes = if swap_total_bytes == 0 {
        0
    } else {
        let Some(free) = swap_free else {
            return Err(proc_value(MEMINFO_PATH, "SwapFree is missing"));
        };
        swap_total_bytes.saturating_sub(free)
    };

    Ok(MemInfo {
        mem_total_bytes,
        mem_available_bytes: mem_available,
        swap_used_bytes,
        swap_total_bytes,
    })
}

/// Parses one `Key: <number> kB` line from `/proc/meminfo` into bytes, or
/// returns `Ok(None)` when `line` does not start with `key`.
fn parse_kib_field(line: &str, key: &str) -> Result<Option<u64>, Unreadable> {
    let Some(rest) = line.strip_prefix(key) else {
        return Ok(None);
    };
    let mut parts = rest.split_whitespace();
    let Some(raw) = parts.next() else {
        return Err(proc_value(MEMINFO_PATH, format!("{key} has no value")));
    };
    let value: u64 = raw.parse().map_err(|_| {
        proc_value(
            MEMINFO_PATH,
            format!("{key} value {raw:?} is not an integer"),
        )
    })?;
    match parts.next() {
        Some("kB") | None => Ok(Some(value.saturating_mul(KIB))),
        Some(unit) => Err(proc_value(
            MEMINFO_PATH,
            format!("{key} has unknown unit {unit:?}"),
        )),
    }
}

/// Builds [`Unreadable::ProcValue`] for `path` and `problem`.
fn proc_value(path: &'static str, problem: impl Into<String>) -> Unreadable {
    Unreadable::ProcValue {
        path,
        problem: problem.into(),
    }
}
