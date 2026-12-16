//! Runs the reclaimers for one reclaim: each one first on a dry run, whose
//! plan the log shows in one line, then for real, until the bytes freed
//! cover the need.

use std::sync::Arc;
use std::time::SystemTime;

use super::{Bytes, Config, Failures, Reclaimed, Reclaimer, Report, Resource, ShownAge};
use crate::daemon::{Log, note};
use crate::job::reclaimer::{self, Ended};

/// What one run of a reclaimer gave: its report, when it printed one, and
/// why it failed, when it did.
struct Run {
    /// The report it printed.
    report: Option<Report>,
    /// Why the run failed.
    failed: Option<String>,
    /// Whether the log already said why it failed.
    logged: bool,
    /// Whether it ran past its ceiling and was left running.
    abandoned: bool,
}

/// Asks each reclaimer of `config` in turn to free `resource`: a dry run
/// first, then, when the dry run plans to free any bytes, the real run. It
/// stops once the bytes freed cover the need or a reclaimer runs past its
/// ceiling and is left running, and returns the bytes the
/// real runs reported freeing. Each reclaimer's outcome goes to `record`,
/// and each failure to `log` in one line; a failure moves on to the next
/// reclaimer. Each dry run's plan goes to `planned` with its reclaimer
/// before the real run starts. When `quiet` holds, the last reclaim of
/// `resource` freed nothing, and a plan to free nothing is not logged
/// again unless it names an item that failed.
pub fn reclaim(
    config: &Config,
    resource: Resource,
    quiet: bool,
    log: &Log,
    record: &mut dyn FnMut(Reclaimed),
    planned: &mut dyn FnMut(&Reclaimer, &Report),
) -> u64 {
    let need = resource.need(config);
    let mut freed = 0_u64;
    for reclaimer in &config.reclaimers {
        let dry = run_once(config, reclaimer, &need, true, log);
        let Some(plan) = dry.report.filter(|_| dry.failed.is_none()) else {
            let failed = dry.failed.unwrap_or_default();
            if !dry.logged {
                note(
                    log,
                    format_args!(
                        "the reclaimer {} failed on a dry run for {need}: {failed}",
                        reclaimer.name
                    ),
                );
            }
            record(outcome(reclaimer, &need, None, Err(failed)));
            if dry.abandoned {
                return freed;
            }
            continue;
        };
        if plan.freed_bytes == 0 && quiet && plan.failures.is_empty() {
            record(outcome(reclaimer, &need, Some(0), Ok(plan.failures)));
            continue;
        }
        planned(reclaimer, &plan);
        note(
            log,
            format_args!(
                "the reclaimer {} would free {} for {need}: {}{}",
                reclaimer.name,
                Bytes(plan.freed_bytes),
                if plan.items.is_empty() {
                    "nothing".to_owned()
                } else {
                    plan.items.join(", ")
                },
                after(&plan.failures)
            ),
        );
        if plan.freed_bytes == 0 {
            record(outcome(reclaimer, &need, Some(0), Ok(plan.failures)));
            continue;
        }
        let real = run_once(config, reclaimer, &need, false, log);
        let (reported, failures) = real
            .report
            .map(|report| (report.freed_bytes, report.failures))
            .unzip();
        let ended = match real.failed {
            Some(failed) => Err(failed),
            None => Ok(failures.unwrap_or_default()),
        };
        match &ended {
            Err(_) if real.logged => {}
            Err(failed) => note(
                log,
                format_args!(
                    "the reclaimer {} failed for {need}: {failed}",
                    reclaimer.name
                ),
            ),
            Ok(failures) => note(
                log,
                format_args!(
                    "the reclaimer {} freed {} for {need}{}",
                    reclaimer.name,
                    Bytes(reported.unwrap_or(0)),
                    after(failures)
                ),
            ),
        }
        record(outcome(reclaimer, &need, reported, ended));
        freed = freed.saturating_add(reported.unwrap_or(0));
        if real.abandoned || freed >= resource.need_bytes(config) {
            return freed;
        }
    }
    freed
}

/// Returns what a log line says after its claim about the items that
/// failed, or nothing when none did.
fn after(failures: &Failures) -> String {
    if failures.is_empty() {
        String::new()
    } else {
        format!("; {failures}")
    }
}

/// Runs `reclaimer` once with `--need need`, and `--dry-run` when `dry`
/// holds. The run fails when the reclaimer exits with a code other than 0,
/// except that a run which exits with 1 and reports at least one failed
/// item succeeds, because it reclaimed the other items. When it runs past the config's timeout, the log says so at once,
/// and the run waits until the reclaimer exits or the config's ceiling
/// passes. Past the ceiling, the log names the reclaimer and its process
/// ID, the run fails and the reclaimer is left running; when it exits
/// later, the log says so once.
fn run_once(config: &Config, reclaimer: &Reclaimer, need: &str, dry: bool, log: &Log) -> Run {
    let mut args = vec!["--need", need];
    if dry {
        args.push("--dry-run");
    }
    let timed_out = format!("ran past its timeout of {}", ShownAge(config.timeout));
    let ceiling = ShownAge(config.ceiling());
    let on_timeout = || {
        note(
            log,
            format_args!(
                "the reclaimer {} {timed_out}, so the daemon starts no other reclaim until it exits or runs past its ceiling of {ceiling}",
                reclaimer.name
            ),
        );
    };
    let (late_log, name) = (Arc::clone(log), reclaimer.name.clone());
    let on_late_exit = move |pid: u32, code: Option<i32>| {
        let how = code.map_or_else(
            || "on a signal".to_owned(),
            |code| format!("with code {code}"),
        );
        note(
            &late_log,
            format_args!(
                "the reclaimer {name} (process {pid}) exited {how} after the daemon stopped waiting for it, so its output is discarded"
            ),
        );
    };
    let ended = reclaimer::run(
        &reclaimer.command,
        &args,
        config.timeout,
        config.ceiling(),
        on_timeout,
        on_late_exit,
    );
    let failed = |why: String, logged: bool| Run {
        report: None,
        failed: Some(why),
        logged,
        abandoned: false,
    };
    match ended {
        Ok(Ended::Exited { code, stdout }) => {
            let parsed = Report::parse(&stdout);
            let failed = match (code, &parsed) {
                (Some(0), Ok(_)) => None,
                (Some(1), Ok(report)) if !report.failures.is_empty() => None,
                (Some(0), Err(error)) => Some(format!("its output is not a report: {error}")),
                (Some(code), _) => Some(format!("it exited with code {code}")),
                (None, _) => Some("a signal ended it".to_owned()),
            };
            Run {
                report: parsed.ok(),
                failed,
                logged: false,
                abandoned: false,
            }
        }
        Ok(Ended::TimedOut) => failed(timed_out, true),
        Ok(Ended::Abandoned { pid }) => {
            note(
                log,
                format_args!(
                    "the reclaimer {} (process {pid}) ran past its ceiling of {ceiling}, so the daemon leaves it running and other reclaims may start",
                    reclaimer.name
                ),
            );
            Run {
                abandoned: true,
                ..failed(format!("ran past its ceiling of {ceiling}"), true)
            }
        }
        Err(error) => failed(
            format!("it could not start {}: {error}", reclaimer.command.program),
            false,
        ),
    }
}

/// Returns the record of `reclaimer`'s reclaim for `need` that ends now:
/// `ended` holds the items that failed, or why the whole reclaim failed.
fn outcome(
    reclaimer: &Reclaimer,
    need: &str,
    freed_bytes: Option<u64>,
    ended: Result<Failures, String>,
) -> Reclaimed {
    let now = SystemTime::now();
    let (failures, failed) = match ended {
        Ok(failures) => (failures, None),
        Err(failed) => (Failures::default(), Some(failed)),
    };
    Reclaimed {
        at: crumbkit::Age::since(now, now),
        reclaimer: reclaimer.name.clone(),
        need: need.to_owned(),
        freed_bytes,
        failed,
        failures,
    }
}
