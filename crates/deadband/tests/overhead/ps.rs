//! Reads a process's CPU time and resident memory with `ps`, as a person
//! would, so the benchmark measures the daemon from outside.

use std::process::Command;

#[cfg(test)]
mod tests;

/// Returns the CPU time, in microseconds, of the process `pid`.
///
/// # Panics
///
/// Panics, naming the command and its output, when `ps` fails or prints
/// what [`cpu_micros`] cannot read.
pub(crate) fn cpu_time(pid: u32) -> u64 {
    let printed = ps("cputime=", pid);
    cpu_micros(&printed).unwrap_or_else(|problem| {
        panic!("ps -o cputime= -p {pid} printed {printed:?}, which {problem}")
    })
}

/// Returns the resident memory, in bytes, of the process `pid`.
///
/// # Panics
///
/// Panics, naming the command and its output, when `ps` fails or prints
/// what [`resident_bytes`] cannot read.
pub(crate) fn resident(pid: u32) -> u64 {
    let printed = ps("rss=", pid);
    resident_bytes(&printed).unwrap_or_else(|problem| {
        panic!("ps -o rss= -p {pid} printed {printed:?}, which {problem}")
    })
}

/// Runs `ps -o <field> -p <pid>` and returns what it printed.
fn ps(field: &str, pid: u32) -> String {
    #[expect(
        clippy::disallowed_methods,
        reason = "the benchmark reads the daemon with ps, as a person would"
    )]
    let output = Command::new("ps")
        .args(["-o", field, "-p", &pid.to_string()])
        .output()
        .unwrap_or_else(|error| panic!("ps -o {field} -p {pid} did not run: {error}"));
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "ps -o {field} -p {pid} failed with {}: {printed:?} {:?}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    printed
}

/// Reads a CPU time that `ps -o cputime=` printed, such as `0:00.05` or
/// `1:02:03.45`, as microseconds. The seconds carry at most six decimals.
pub(crate) fn cpu_micros(printed: &str) -> Result<u64, String> {
    let text = printed.trim();
    let mut parts = text.rsplit(':');
    let seconds = parts.next().ok_or("is empty")?;
    let minutes = parts.next().ok_or("has no minutes")?;
    let hours = parts.next().unwrap_or("0");
    if parts.next().is_some() {
        return Err("has more than hours, minutes and seconds".to_owned());
    }
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    if fraction.len() > 6 {
        return Err("has more than six decimals".to_owned());
    }
    let number = |part: &str| -> Result<u64, String> {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("holds {part:?} where a number belongs"));
        }
        part.parse()
            .map_err(|error| format!("holds {part:?}: {error}"))
    };
    let micros = if fraction.is_empty() {
        0
    } else {
        number(&format!("{fraction:0<6}"))?
    };
    let (hours, minutes, whole) = (number(hours)?, number(minutes)?, number(whole)?);
    hours
        .checked_mul(3_600)
        .and_then(|secs| secs.checked_add(minutes.checked_mul(60)?))
        .and_then(|secs| secs.checked_add(whole))
        .and_then(|secs| secs.checked_mul(1_000_000))
        .and_then(|us| us.checked_add(micros))
        .ok_or_else(|| "is too large".to_owned())
}

/// Reads a resident memory size that `ps -o rss=` printed, in kibibytes,
/// as bytes.
pub(crate) fn resident_bytes(printed: &str) -> Result<u64, String> {
    let text = printed.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("is not a number of kibibytes".to_owned());
    }
    text.parse::<u64>()
        .ok()
        .and_then(|kib| kib.checked_mul(1_024))
        .ok_or_else(|| "is too large".to_owned())
}
