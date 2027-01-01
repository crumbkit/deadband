//! Tests of the probe's parsing of each sysctl value.

use super::sysctl::{Swap, parse_pressure, parse_swap};
use super::{Pressure, Unreadable};

/// The bytes that `vm.swapusage` returns: total, available and used bytes,
/// the page size and whether swap is encrypted.
fn swap_usage(total: u64, available: u64, used: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&total.to_ne_bytes());
    bytes.extend_from_slice(&available.to_ne_bytes());
    bytes.extend_from_slice(&used.to_ne_bytes());
    bytes.extend_from_slice(&16_384_u32.to_ne_bytes());
    bytes.extend_from_slice(&1_u32.to_ne_bytes());
    bytes
}

#[test]
fn pressure_level_1_is_normal() {
    assert_eq!(
        parse_pressure(&1_i32.to_ne_bytes()).ok(),
        Some(Pressure::Normal)
    );
}

#[test]
fn pressure_level_2_is_warn() {
    assert_eq!(
        parse_pressure(&2_i32.to_ne_bytes()).ok(),
        Some(Pressure::Warn)
    );
}

#[test]
fn pressure_level_4_is_critical() {
    assert_eq!(
        parse_pressure(&4_i32.to_ne_bytes()).ok(),
        Some(Pressure::Critical)
    );
}

#[test]
fn an_unknown_pressure_level_is_unreadable() {
    assert!(matches!(
        parse_pressure(&3_i32.to_ne_bytes()),
        Err(Unreadable::Value { .. })
    ));
}

#[test]
fn a_pressure_level_of_the_wrong_length_is_unreadable() {
    assert!(matches!(
        parse_pressure(&[1, 0]),
        Err(Unreadable::Value { .. })
    ));
}

#[test]
fn swap_usage_gives_the_used_and_total_bytes() {
    let swap = parse_swap(&swap_usage(13_958_643_712, 1_789_394_944, 12_169_248_768)).ok();
    assert_eq!(
        swap,
        Some(Swap {
            used_bytes: 12_169_248_768,
            total_bytes: 13_958_643_712,
        })
    );
}

#[test]
fn swap_usage_of_the_wrong_length_is_unreadable() {
    let mut bytes = swap_usage(1, 1, 0);
    bytes.truncate(24);
    assert!(matches!(parse_swap(&bytes), Err(Unreadable::Value { .. })));
}

#[test]
fn pressure_names_read_as_the_kernel_levels() {
    let names: Vec<String> = [Pressure::Normal, Pressure::Warn, Pressure::Critical]
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(names, ["normal", "warn", "critical"]);
}

#[cfg(target_os = "macos")]
#[test]
fn the_macos_probe_reads_the_machine() {
    use super::{Probe, System};

    let sample = System.sample().expect("the macOS probe reads the machine");
    assert!(sample.swap_used_bytes <= sample.swap_total_bytes);
    assert!(sample.load_1m >= 0.0);
}

#[cfg(feature = "cli")]
#[test]
fn a_value_of_an_unknown_form_offers_no_retry() {
    use crumbkit::{Failure, Recovery};

    let failure = parse_pressure(&3_i32.to_ne_bytes()).expect_err("level 3 is unknown");
    assert!(matches!(failure.recovery(), Recovery::None { .. }));
}

#[cfg(feature = "cli")]
#[test]
fn a_failed_load_reading_offers_a_retry() {
    use crumbkit::{Failure, Recovery};

    assert!(matches!(Unreadable::Load.recovery(), Recovery::Retry));
}

#[test]
fn the_system_probe_reads_the_free_and_total_disk_of_a_directory() {
    use super::{Probe, System};

    let disk = System
        .disk(&std::env::temp_dir())
        .expect("the temporary directory's disk reads");
    assert!(disk.total_bytes > 0);
    assert!(disk.free_bytes <= disk.total_bytes);
}

#[test]
fn the_system_probe_says_why_it_cannot_read_a_missing_directory() {
    use super::{Probe, System};

    let missing = std::env::temp_dir().join("deadband-test-no-such-directory");
    let error = System
        .disk(&missing)
        .expect_err("a missing directory has no disk");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[cfg(feature = "cli")]
#[test]
fn a_failed_sysctl_names_the_sysctl_in_its_fields() {
    use crumbkit::{Failure, FieldValue};

    let failure = parse_pressure(&3_i32.to_ne_bytes()).expect_err("level 3 is unknown");
    let fields = failure.fields();
    assert_eq!(fields.len(), 1, "{fields:?}");
    assert_eq!(fields[0].name(), "sysctl");
    assert_eq!(
        fields[0].value(),
        &FieldValue::from("kern.memorystatus_vm_pressure_level")
    );
}

#[cfg(feature = "cli")]
#[test]
fn a_failed_load_reading_has_no_fields() {
    use crumbkit::Failure;

    assert!(Unreadable::Load.fields().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn the_per_user_temporary_directory_is_an_existing_absolute_directory_without_a_nul() {
    let directory = super::user_temp_dir().expect("macOS knows the per-user temporary directory");

    assert!(directory.is_absolute(), "{directory:?}");
    assert!(directory.is_dir(), "{directory:?}");
    assert!(!directory.to_string_lossy().contains('\0'), "{directory:?}");
}

mod linux_parsers {
    use super::super::linux::{
        LOADAVG_PATH, MEMINFO_PATH, MemInfo, PSI_MEMORY_PATH, parse_loadavg, parse_meminfo,
        parse_psi_memory, resolve_memory_pressure,
    };
    use super::super::{Pressure, Unreadable};

    #[test]
    fn loadavg_reads_the_1_minute_load_average() {
        let load = parse_loadavg("1.42 0.98 0.75 2/412 12345\n").expect("loadavg parses");
        assert!((load - 1.42).abs() < f64::EPSILON, "{load}");
    }

    #[test]
    fn loadavg_refuses_empty_negative_and_non_numeric_input() {
        for bad in ["", "   \n", "-0.5 0.0 0.0\n", "NaN 0.0 0.0\n", "abc 0.0\n"] {
            assert!(
                matches!(
                    parse_loadavg(bad),
                    Err(Unreadable::ProcValue {
                        path: LOADAVG_PATH,
                        ..
                    })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn psi_memory_classifies_normal_warn_and_critical_from_some_avg10() {
        let normal = "some avg10=4.99 avg60=1.00 avg300=0.50 total=100\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_psi_memory(normal).ok(), Some(Pressure::Normal));

        let warn = "some avg10=5.00 avg60=2.00 avg300=1.00 total=200\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_psi_memory(warn).ok(), Some(Pressure::Warn));

        let warn_high = "some avg10=24.99 avg60=10.00 avg300=5.00 total=300\n";
        assert_eq!(parse_psi_memory(warn_high).ok(), Some(Pressure::Warn));

        let critical = "some avg10=25.00 avg60=12.00 avg300=6.00 total=400\n";
        assert_eq!(parse_psi_memory(critical).ok(), Some(Pressure::Critical));
    }

    #[test]
    fn psi_memory_refuses_missing_some_line_or_malformed_avg10() {
        for bad in [
            "",
            "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
            "some avg60=1.00 avg300=0.50 total=100\n",
            "some avg10=bad avg60=0.00\n",
            "some avg10=-1.0 avg60=0.00\n",
        ] {
            assert!(
                matches!(
                    parse_psi_memory(bad),
                    Err(Unreadable::ProcValue {
                        path: PSI_MEMORY_PATH,
                        ..
                    })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn meminfo_reads_memory_and_swap_and_classifies_fallback_pressure() {
        let sample = "\
MemTotal:       10000000 kB
MemFree:         1000000 kB
MemAvailable:    1200000 kB
SwapTotal:       4000000 kB
SwapFree:        1500000 kB
";
        let info = parse_meminfo(sample).expect("meminfo parses");
        assert_eq!(
            info,
            MemInfo {
                mem_total_bytes: 10_000_000 * 1024,
                mem_available_bytes: Some(1_200_000 * 1024),
                swap_used_bytes: 2_500_000 * 1024,
                swap_total_bytes: 4_000_000 * 1024,
            }
        );
        assert_eq!(info.pressure().ok(), Some(Pressure::Normal));

        let warn = MemInfo {
            mem_available_bytes: Some(1_199_999 * 1024),
            ..info
        };
        assert_eq!(warn.pressure().ok(), Some(Pressure::Warn));

        let at_5_percent = MemInfo {
            mem_available_bytes: Some(500_000 * 1024),
            ..info
        };
        assert_eq!(at_5_percent.pressure().ok(), Some(Pressure::Warn));

        let critical = MemInfo {
            mem_available_bytes: Some(499_999 * 1024),
            ..info
        };
        assert_eq!(critical.pressure().ok(), Some(Pressure::Critical));
    }

    #[test]
    fn meminfo_handles_zero_or_absent_swap_and_saturates_swap_used() {
        let no_swap = "MemTotal: 8000000 kB\nMemAvailable: 4000000 kB\n";
        let info = parse_meminfo(no_swap).expect("meminfo without swap parses");
        assert_eq!(info.swap_total_bytes, 0);
        assert_eq!(info.swap_used_bytes, 0);

        let raced_swap = "MemTotal: 8000000 kB\nMemAvailable: 4000000 kB\nSwapTotal: 1000 kB\nSwapFree: 2000 kB\n";
        let info = parse_meminfo(raced_swap).expect("raced swap saturates to 0");
        assert_eq!(info.swap_used_bytes, 0);
        assert_eq!(info.swap_total_bytes, 1000 * 1024);
    }

    #[test]
    fn meminfo_refuses_missing_required_fields_or_unknown_units() {
        for bad in [
            "MemFree: 1000 kB\n",
            "MemTotal: 8000 kB\nSwapTotal: 1000 kB\n",
            "MemTotal: 8000 MB\n",
            "MemTotal: notanumber kB\n",
        ] {
            assert!(
                matches!(
                    parse_meminfo(bad),
                    Err(Unreadable::ProcValue {
                        path: MEMINFO_PATH,
                        ..
                    })
                ),
                "{bad:?}"
            );
        }
        let missing_avail =
            parse_meminfo("MemTotal: 8000 kB\n").expect("parses without MemAvailable");
        assert!(matches!(
            missing_avail.pressure(),
            Err(Unreadable::ProcValue {
                path: MEMINFO_PATH,
                ..
            })
        ));
    }

    #[cfg(feature = "cli")]
    #[test]
    fn proc_errors_report_expected_recovery_and_path_field() {
        use crumbkit::{Failure, FieldValue, Recovery};

        let io_err = Unreadable::Proc {
            path: LOADAVG_PATH,
            error: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        assert!(matches!(io_err.recovery(), Recovery::Retry));
        assert_eq!(io_err.fields()[0].name(), "path");
        assert_eq!(io_err.fields()[0].value(), &FieldValue::from(LOADAVG_PATH));

        let parse_err = parse_loadavg("").expect_err("empty loadavg fails");
        assert!(matches!(parse_err.recovery(), Recovery::None { .. }));
        assert_eq!(parse_err.fields()[0].name(), "path");
        assert_eq!(
            parse_err.fields()[0].value(),
            &FieldValue::from(LOADAVG_PATH)
        );
    }

    #[test]
    fn unparsable_or_absent_psi_falls_back_to_meminfo_pressure() {
        let warn_mem = MemInfo {
            mem_total_bytes: 10_000_000 * 1024,
            mem_available_bytes: Some(800_000 * 1024),
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        };
        assert_eq!(
            resolve_memory_pressure(None, warn_mem).ok(),
            Some(Pressure::Warn)
        );
        assert_eq!(
            resolve_memory_pressure(Some("unexpected format\n"), warn_mem).ok(),
            Some(Pressure::Warn)
        );
        assert_eq!(
            resolve_memory_pressure(
                Some("some avg10=30.00 avg60=10.00 avg300=5.00 total=100\n"),
                warn_mem
            )
            .ok(),
            Some(Pressure::Critical)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_probe_reads_the_machine() {
        use super::super::{Probe, System};

        let sample = System.sample().expect("the Linux probe reads the machine");
        assert!(sample.swap_used_bytes <= sample.swap_total_bytes);
        assert!(sample.load_1m >= 0.0);
    }
}
