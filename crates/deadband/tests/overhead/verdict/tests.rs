use std::cell::RefCell;

use super::{Attempt, Measure, Verdict, attempts, decide, p95};

/// The measures that have a limit, in their own units. Client start-up has
/// none: the benchmark reports it and never fails on it.
const MEASURES: [Measure; 3] = [Measure::IdleCpu, Measure::Memory, Measure::Answer];

/// The measures that the control decides, which every measure but memory
/// is.
const CONTROLLED: [Measure; 3] = [Measure::IdleCpu, Measure::Answer, Measure::Startup];

/// The measures that the control decides and that have a limit.
const CONTROLLED_WITH_LIMIT: [Measure; 2] = [Measure::IdleCpu, Measure::Answer];

/// Returns the limit of `measure`, which every measure the tests give it
/// has.
fn limit(measure: Measure) -> u64 {
    measure
        .limit()
        .unwrap_or_else(|| panic!("{measure:?} has no limit"))
}

/// A value over 5 ms that a measure in microseconds could take: the client
/// start-up p95 that GitHub's macOS runner measured.
const OVER_FIVE_MS: u64 = 9_560;

/// Returns a value that fails `measure` when it has a limit, and otherwise
/// a client start-up over 5 ms.
fn high(measure: Measure) -> u64 {
    measure.limit().unwrap_or(OVER_FIVE_MS)
}

/// Returns an attempt whose controls before and after were fast, on a
/// machine whose load per core is as high as a GitHub macOS runner
/// reports, which measured `value`.
fn quiet(value: u64) -> Attempt {
    Attempt {
        load: 10.8,
        control_before_us: Some(300),
        control_after_us: Some(400),
        value: Some(value),
    }
}

/// Returns an attempt whose control after it took `control` microseconds
/// at p95, which measured `value`.
fn ended_slow(control: u64, value: u64) -> Attempt {
    Attempt {
        control_after_us: Some(control),
        ..quiet(value)
    }
}

#[test]
fn a_quiet_measure_at_its_limit_fails() {
    for measure in MEASURES {
        let verdict = decide(measure, &[quiet(limit(measure))]);
        assert_eq!(
            verdict,
            Verdict::Over {
                value: limit(measure),
                attempt: 1,
                control_us: Some(400),
                load: 10.8
            },
            "{measure:?}"
        );
        assert!(!verdict.passes(), "{measure:?}");
    }
}

#[test]
fn a_quiet_measure_just_under_its_limit_passes() {
    for measure in MEASURES {
        let value = limit(measure) - 1;
        let verdict = decide(measure, &[quiet(value)]);
        assert_eq!(
            verdict,
            Verdict::Inside {
                value,
                attempt: 1,
                control_us: Some(400),
                load: 10.8
            },
            "{measure:?}"
        );
        assert!(verdict.passes(), "{measure:?}");
    }
}

#[test]
fn a_quiet_client_start_up_over_five_milliseconds_is_reported_and_passes() {
    let verdict = decide(Measure::Startup, &[quiet(OVER_FIVE_MS)]);
    assert_eq!(
        verdict,
        Verdict::Reported {
            value: OVER_FIVE_MS,
            attempt: 1,
            control_us: Some(400),
            load: 10.8
        }
    );
    assert!(verdict.passes());
}

#[test]
fn a_quiet_daemon_answer_over_five_milliseconds_still_fails() {
    let verdict = decide(Measure::Answer, &[quiet(OVER_FIVE_MS)]);
    assert_eq!(
        verdict,
        Verdict::Over {
            value: OVER_FIVE_MS,
            attempt: 1,
            control_us: Some(400),
            load: 10.8
        }
    );
    assert!(!verdict.passes());
}

#[test]
fn client_start_up_has_no_limit_and_the_other_measures_keep_theirs() {
    assert_eq!(Measure::Startup.limit(), None);
    assert_eq!(Measure::IdleCpu.limit(), Some(10_000));
    assert_eq!(Measure::Memory.limit(), Some(50_000_000));
    assert_eq!(Measure::Answer.limit(), Some(5_000));
}

#[test]
fn a_high_load_average_with_a_fast_control_is_quiet() {
    for measure in CONTROLLED {
        let busy = Attempt {
            load: 50.0,
            ..quiet(high(measure))
        };
        assert!(measure.is_quiet(&busy), "{measure:?}");
    }
    for measure in CONTROLLED_WITH_LIMIT {
        let busy = Attempt {
            load: 50.0,
            ..quiet(limit(measure))
        };
        assert!(!decide(measure, &[busy]).passes(), "{measure:?}");
    }
}

#[test]
fn a_measure_whose_every_control_is_slow_is_not_measured_and_passes() {
    for measure in CONTROLLED {
        let over = high(measure);
        let verdict = decide(
            measure,
            &[
                ended_slow(1_000, over),
                ended_slow(2_000, over),
                ended_slow(1_500, over),
            ],
        );
        assert_eq!(
            verdict,
            Verdict::NotMeasured {
                control_us: Some(1_500),
                load: 10.8
            },
            "{measure:?}"
        );
        assert!(verdict.passes(), "{measure:?}");
    }
}

#[test]
fn an_attempt_whose_control_before_it_was_slow_is_not_quiet() {
    for measure in CONTROLLED {
        let slow_start = Attempt {
            control_before_us: Some(1_000),
            ..quiet(high(measure))
        };
        assert!(!measure.is_quiet(&slow_start), "{measure:?}");
        assert_eq!(
            decide(measure, &[slow_start]),
            Verdict::NotMeasured {
                control_us: Some(1_000),
                load: 10.8
            },
            "{measure:?}"
        );
    }
}

#[test]
fn an_attempt_whose_control_after_it_was_slow_is_not_quiet() {
    for measure in CONTROLLED {
        assert!(
            !measure.is_quiet(&ended_slow(1_000, high(measure))),
            "{measure:?}"
        );
    }
}

#[test]
fn an_attempt_whose_controls_are_just_under_one_millisecond_is_decided() {
    let fast = Attempt {
        control_before_us: Some(999),
        control_after_us: Some(999),
        ..quiet(10)
    };
    for measure in CONTROLLED_WITH_LIMIT {
        assert_eq!(
            decide(measure, &[fast]),
            Verdict::Inside {
                value: 10,
                attempt: 1,
                control_us: Some(999),
                load: 10.8
            },
            "{measure:?}"
        );
    }
}

#[test]
fn an_attempt_that_took_no_control_after_it_is_not_quiet() {
    let untaken = Attempt {
        control_after_us: None,
        ..quiet(10)
    };
    for measure in CONTROLLED {
        assert!(!measure.is_quiet(&untaken), "{measure:?}");
    }
}

#[test]
fn the_first_quiet_attempt_decides() {
    let over = limit(Measure::Answer);
    let taken = [ended_slow(1_300, over), quiet(40), quiet(over)];
    assert_eq!(
        decide(Measure::Answer, &taken),
        Verdict::Inside {
            value: 40,
            attempt: 2,
            control_us: Some(400),
            load: 10.8
        }
    );
}

#[test]
fn resident_memory_is_decided_when_the_control_is_slow_or_not_taken() {
    let limit = limit(Measure::Memory);
    let reading = Attempt {
        load: 3.0,
        control_before_us: None,
        control_after_us: None,
        value: Some(limit),
    };
    assert!(Measure::Memory.is_quiet(&reading));
    assert_eq!(
        decide(Measure::Memory, &[reading]),
        Verdict::Over {
            value: limit,
            attempt: 1,
            control_us: None,
            load: 3.0
        }
    );
    assert!(Measure::Memory.is_quiet(&ended_slow(5_000, 1)));
}

/// What [`attempts`] did, in order: `Took(n)` for the `n`th attempt, from
/// 1, and `Waited` for each wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Took(usize),
    Waited,
}

/// Runs [`attempts`] for `measure` over `outcomes`, one attempt each, and
/// returns what it took and the steps it made.
fn run(measure: Measure, outcomes: &[Attempt]) -> (Vec<Attempt>, Vec<Step>) {
    let steps = RefCell::new(Vec::new());
    let mut next = outcomes.iter();
    let mut number = 0;
    let taken = attempts(
        measure,
        || {
            number += 1;
            steps.borrow_mut().push(Step::Took(number));
            *next
                .next()
                .unwrap_or_else(|| panic!("attempt {number} is past the outcomes given"))
        },
        || steps.borrow_mut().push(Step::Waited),
    );
    (taken, steps.into_inner())
}

#[test]
fn the_attempts_wait_between_attempts_and_not_before_the_first_or_after_the_last() {
    let slow = ended_slow(2_000, 1);
    let (taken, steps) = run(Measure::Answer, &[slow, slow, slow]);
    assert_eq!(taken, [slow, slow, slow]);
    assert_eq!(
        steps,
        [
            Step::Took(1),
            Step::Waited,
            Step::Took(2),
            Step::Waited,
            Step::Took(3)
        ]
    );
}

#[test]
fn the_attempts_stop_at_the_first_quiet_one_without_waiting_after_it() {
    let slow = ended_slow(2_000, 1);
    let (taken, steps) = run(Measure::Startup, &[slow, quiet(1)]);
    assert_eq!(taken, [slow, quiet(1)]);
    assert_eq!(steps, [Step::Took(1), Step::Waited, Step::Took(2)]);

    let (taken, steps) = run(Measure::IdleCpu, &[quiet(1)]);
    assert_eq!(taken, [quiet(1)]);
    assert_eq!(steps, [Step::Took(1)]);
}

#[test]
fn p95_is_the_nearest_rank_95th_percentile() {
    let mut thousand: Vec<u64> = (1..=1_000).rev().collect();
    assert_eq!(p95(&mut thousand), Some(950));
    let mut two_hundred: Vec<u64> = (1..=200).collect();
    assert_eq!(p95(&mut two_hundred), Some(190));
    let mut twenty: Vec<u64> = (1..=20).collect();
    assert_eq!(p95(&mut twenty), Some(19));
    assert_eq!(p95(&mut [7]), Some(7));
    assert_eq!(p95(&mut []), None);
}

#[test]
fn a_decided_line_names_the_value_the_limit_the_attempt_the_control_and_the_load() {
    let line = Measure::Answer.line(&Verdict::Inside {
        value: 1_250,
        attempt: 2,
        control_us: Some(310),
        load: 10.84,
    });
    assert_eq!(
        line,
        "daemon answer p95: 1.250 ms, limit 5.000 ms, attempt 2, control p95 0.310 ms, load 10.84 per core: inside"
    );
    let line = Measure::IdleCpu.line(&Verdict::Over {
        value: 12_345,
        attempt: 1,
        control_us: Some(500),
        load: 0.5,
    });
    assert_eq!(
        line,
        "idle CPU: 1.234% of one core, limit 1.000% of one core, attempt 1, control p95 0.500 ms, load 0.50 per core: over the limit"
    );
    let line = Measure::Memory.line(&Verdict::Inside {
        value: 9_000_000,
        attempt: 1,
        control_us: None,
        load: 3.0,
    });
    assert_eq!(
        line,
        "peak resident memory: 9.0 MB, limit 50.0 MB, attempt 1, control p95 not taken, load 3.00 per core: inside"
    );
}

#[test]
fn a_reported_line_names_the_value_the_attempt_the_control_and_the_load_and_no_limit() {
    let line = Measure::Startup.line(&Verdict::Reported {
        value: OVER_FIVE_MS,
        attempt: 1,
        control_us: Some(400),
        load: 10.84,
    });
    assert_eq!(
        line,
        "client start-up p95: 9.560 ms, no limit, attempt 1, control p95 0.400 ms, load 10.84 per core: reported only"
    );
}

#[test]
fn a_line_that_was_not_measured_names_the_control_and_the_load() {
    let line = Measure::Startup.line(&Verdict::NotMeasured {
        control_us: Some(1_200),
        load: 10.84,
    });
    assert_eq!(
        line,
        "client start-up p95: not measured: control p95 1.200 ms, load 10.84 per core"
    );
    let line = Measure::IdleCpu.line(&Verdict::NotMeasured {
        control_us: None,
        load: 2.0,
    });
    assert_eq!(
        line,
        "idle CPU: not measured: control p95 not taken, load 2.00 per core"
    );
}
