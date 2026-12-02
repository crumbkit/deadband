use super::{Attempt, Measure, Verdict, decide, p95};

/// The measures, each with its limit in its own unit.
const MEASURES: [Measure; 4] = [
    Measure::IdleCpu,
    Measure::Memory,
    Measure::Answer,
    Measure::Startup,
];

/// Returns an attempt on a quiet machine with a fast control that measured
/// `value`.
fn quiet(value: u64) -> Attempt {
    Attempt {
        load_start: 0.4,
        load_end: 0.5,
        control_p95_us: Some(300),
        value: Some(value),
    }
}

/// Returns an attempt whose load per core at its start was `load`, which
/// the benchmark skipped without measuring.
fn loaded(load: f64) -> Attempt {
    Attempt {
        load_start: load,
        load_end: load,
        control_p95_us: None,
        value: None,
    }
}

#[test]
fn a_quiet_measure_at_its_limit_fails() {
    for measure in MEASURES {
        let verdict = decide(measure, &[quiet(measure.limit())]);
        assert_eq!(
            verdict,
            Verdict::Over {
                value: measure.limit(),
                attempt: 1,
                load: 0.5
            },
            "{measure:?}"
        );
        assert!(!verdict.passes(), "{measure:?}");
    }
}

#[test]
fn a_quiet_measure_just_under_its_limit_passes() {
    for measure in MEASURES {
        let value = measure.limit() - 1;
        let verdict = decide(measure, &[quiet(value)]);
        assert_eq!(
            verdict,
            Verdict::Inside {
                value,
                attempt: 1,
                load: 0.5
            },
            "{measure:?}"
        );
        assert!(verdict.passes(), "{measure:?}");
    }
}

#[test]
fn a_measure_whose_every_attempt_is_loaded_is_not_measured_and_passes() {
    for measure in [Measure::IdleCpu, Measure::Answer, Measure::Startup] {
        let verdict = decide(measure, &[loaded(1.2), loaded(1.5), loaded(2.0)]);
        assert_eq!(
            verdict,
            Verdict::NotMeasured {
                load: 2.0,
                control_p95_us: None
            },
            "{measure:?}"
        );
        assert!(verdict.passes(), "{measure:?}");
    }
}

#[test]
fn an_attempt_whose_load_rose_by_its_end_is_loaded() {
    let rose = Attempt {
        load_end: 1.01,
        ..quiet(Measure::Answer.limit())
    };
    let verdict = decide(Measure::Answer, &[rose]);
    assert!(
        matches!(verdict, Verdict::NotMeasured { load, .. } if (load - 1.01).abs() < f64::EPSILON),
        "{verdict:?}"
    );
}

#[test]
fn a_load_of_exactly_one_per_core_is_quiet() {
    let full = Attempt {
        load_start: 1.0,
        load_end: 1.0,
        ..quiet(1)
    };
    assert_eq!(
        decide(Measure::IdleCpu, &[full]),
        Verdict::Inside {
            value: 1,
            attempt: 1,
            load: 1.0
        }
    );
}

#[test]
fn a_timed_case_with_a_slow_control_is_not_measured() {
    let slow = Attempt {
        control_p95_us: Some(1_000),
        ..quiet(Measure::Answer.limit())
    };
    for measure in [Measure::Answer, Measure::Startup] {
        assert_eq!(
            decide(measure, &[slow]),
            Verdict::NotMeasured {
                load: 0.5,
                control_p95_us: Some(1_000)
            },
            "{measure:?}"
        );
    }
}

#[test]
fn a_timed_case_with_a_control_just_under_one_millisecond_is_decided() {
    let fast = Attempt {
        control_p95_us: Some(999),
        ..quiet(10)
    };
    assert_eq!(
        decide(Measure::Startup, &[fast]),
        Verdict::Inside {
            value: 10,
            attempt: 1,
            load: 0.5
        }
    );
}

#[test]
fn idle_cpu_is_decided_without_a_control() {
    let no_control = Attempt {
        control_p95_us: None,
        ..quiet(Measure::IdleCpu.limit())
    };
    assert_eq!(
        decide(Measure::IdleCpu, &[no_control]),
        Verdict::Over {
            value: Measure::IdleCpu.limit(),
            attempt: 1,
            load: 0.5
        }
    );
}

#[test]
fn the_first_quiet_attempt_decides() {
    let over = Measure::Answer.limit();
    let attempts = [
        Attempt {
            load_start: 1.3,
            ..quiet(over)
        },
        quiet(40),
        quiet(over),
    ];
    assert_eq!(
        decide(Measure::Answer, &attempts),
        Verdict::Inside {
            value: 40,
            attempt: 2,
            load: 0.5
        }
    );
}

#[test]
fn resident_memory_is_decided_when_every_attempt_is_loaded() {
    let limit = Measure::Memory.limit();
    let reading = Attempt {
        value: Some(limit),
        ..loaded(3.0)
    };
    assert_eq!(
        decide(Measure::Memory, &[reading]),
        Verdict::Over {
            value: limit,
            attempt: 1,
            load: 3.0
        }
    );
}

#[test]
fn the_quiet_test_stops_the_attempts_at_the_first_quiet_one() {
    assert!(Measure::Answer.is_quiet(&quiet(1)));
    assert!(!Measure::Answer.is_quiet(&loaded(1.1)));
    assert!(Measure::Memory.is_quiet(&Attempt {
        value: Some(1),
        ..loaded(5.0)
    }));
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
fn a_decided_line_names_the_value_the_limit_the_attempt_and_the_load() {
    let line = Measure::Answer.line(&Verdict::Inside {
        value: 1_250,
        attempt: 2,
        load: 0.25,
    });
    assert_eq!(
        line,
        "daemon answer p95: 1.250 ms, limit 5.000 ms, attempt 2, load 0.25 per core: inside"
    );
    let line = Measure::IdleCpu.line(&Verdict::Over {
        value: 12_345,
        attempt: 1,
        load: 0.5,
    });
    assert_eq!(
        line,
        "idle CPU: 1.234% of one core, limit 1.000% of one core, attempt 1, load 0.50 per core: over the limit"
    );
    let line = Measure::Memory.line(&Verdict::Inside {
        value: 9_000_000,
        attempt: 1,
        load: 3.0,
    });
    assert_eq!(
        line,
        "peak resident memory: 9.0 MB, limit 50.0 MB, attempt 1, load 3.00 per core: inside"
    );
}

#[test]
fn a_line_that_was_not_measured_names_the_load_and_the_control() {
    let line = Measure::Startup.line(&Verdict::NotMeasured {
        load: 1.5,
        control_p95_us: Some(1_200),
    });
    assert_eq!(
        line,
        "client start-up p95: not measured: load 1.50 per core, control p95 1.200 ms"
    );
    let line = Measure::IdleCpu.line(&Verdict::NotMeasured {
        load: 2.0,
        control_p95_us: None,
    });
    assert_eq!(
        line,
        "idle CPU: not measured: load 2.00 per core, control p95 not taken"
    );
}
