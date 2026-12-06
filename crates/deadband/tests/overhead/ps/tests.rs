use super::{cpu_micros, resident_bytes};

#[test]
fn cpu_time_in_minutes_and_seconds_reads_as_microseconds() {
    assert_eq!(cpu_micros("  0:00.05\n"), Ok(50_000));
    assert_eq!(cpu_micros("1:02.50"), Ok(62_500_000));
}

#[test]
fn cpu_time_with_hours_reads_as_microseconds() {
    assert_eq!(cpu_micros("1:02:03.45"), Ok(3_723_450_000));
}

#[test]
fn cpu_time_that_is_not_a_time_is_refused() {
    assert!(cpu_micros("").is_err());
    assert!(cpu_micros("0:xx.05").is_err());
    assert!(cpu_micros("1:2:3:4.00").is_err());
}

#[test]
fn resident_memory_in_kibibytes_reads_as_bytes() {
    assert_eq!(resident_bytes("  2976\n"), Ok(2_976 * 1_024));
}

#[test]
fn resident_memory_that_is_not_a_number_is_refused() {
    assert!(resident_bytes("").is_err());
    assert!(resident_bytes("12k").is_err());
}
