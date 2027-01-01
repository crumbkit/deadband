//! Tests of the admission rule, parallelism, and the FIFO queue.
//! Each test of a hold has a twin that admits the same job when the one
//! reading that held it changes.

use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use super::{
    GIB, Hold, JobId, Limits, Queue, RECENT, Reading, Running, Threads, admits, disk_slot_cap,
};
use crate::probe::{Disk, Pressure};

/// Returns `n` as a positive number.
fn positive(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).expect("the test passes a positive number")
}

/// Limits of `max_jobs` jobs on a machine with `cores` cores.
fn limits(max_jobs: usize, cores: usize) -> Limits {
    Limits {
        max_jobs: positive(max_jobs),
        cores: Some(positive(cores)),
    }
}

/// `all` running jobs whose threads started in the last minute add up to
/// `recent_threads`.
fn running(all: usize, recent_threads: usize) -> Running {
    Running {
        all,
        recent_threads,
    }
}

/// Starts the jobs of `queue` that may start at `now`, as
/// [`Queue::admit`] does, and returns each one's number with its count of
/// threads.
fn admitted<J>(
    queue: &mut Queue<J>,
    reading: Option<&Reading>,
    limits: &Limits,
    now: Instant,
) -> Vec<(JobId, usize)> {
    queue
        .admit(reading, limits, now)
        .into_iter()
        .map(|(id, threads)| (id, threads.get()))
        .collect()
}

/// A disk with `free` of `total` GiB free.
fn disk(free: u64, total: u64) -> Disk {
    Disk {
        free_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

/// A reading with `pressure`, a load of `load_1m` and 500 of 1000 GiB free.
fn reading(pressure: Pressure, load_1m: f64) -> Reading {
    Reading {
        pressure,
        load_1m,
        disk: Some(disk(500, 1000)),
    }
}

/// A calm machine: normal pressure, a load of 1 and a mostly empty disk.
fn calm() -> Reading {
    reading(Pressure::Normal, 1.0)
}

#[test]
fn a_job_starts_under_normal_pressure_when_fewer_than_max_jobs_run() {
    assert_eq!(
        admits(Some(&calm()), &running(1, 0), &limits(2, 16)),
        Ok(())
    );
}

#[test]
fn a_job_waits_under_normal_pressure_when_max_jobs_run() {
    assert_eq!(
        admits(Some(&calm()), &running(2, 0), &limits(2, 16)),
        Err(Hold::Full { max_jobs: 2 })
    );
}

#[test]
fn a_job_waits_under_warn_pressure_while_another_job_runs() {
    let warn = reading(Pressure::Warn, 1.0);
    assert_eq!(
        admits(Some(&warn), &running(1, 0), &limits(4, 16)),
        Err(Hold::Memory {
            pressure: Pressure::Warn
        })
    );
}

#[test]
fn a_job_waits_under_critical_pressure_while_another_job_runs() {
    let critical = reading(Pressure::Critical, 1.0);
    assert_eq!(
        admits(Some(&critical), &running(1, 0), &limits(4, 16)),
        Err(Hold::Memory {
            pressure: Pressure::Critical
        })
    );
}

#[test]
fn a_job_starts_under_critical_pressure_when_nothing_runs() {
    let critical = reading(Pressure::Critical, 1.0);
    assert_eq!(
        admits(Some(&critical), &running(0, 0), &limits(1, 16)),
        Ok(())
    );
}

#[test]
fn a_job_starts_when_the_probe_could_not_read_the_machine_and_a_place_is_free() {
    assert_eq!(admits(None, &running(3, 0), &limits(4, 16)), Ok(()));
}

#[test]
fn a_job_waits_for_a_place_when_the_probe_could_not_read_the_machine() {
    assert_eq!(
        admits(None, &running(3, 0), &limits(3, 16)),
        Err(Hold::Full { max_jobs: 3 })
    );
}

#[test]
fn a_job_waits_while_the_load_and_the_jobs_started_in_the_last_minute_exceed_the_cores() {
    let busy = reading(Pressure::Normal, 10.0);
    assert_eq!(
        admits(Some(&busy), &running(1, 8), &limits(4, 16)),
        Err(Hold::Load {
            projected: 18.0,
            cores: 16
        })
    );
}

#[test]
fn a_job_starts_while_the_load_and_the_jobs_started_in_the_last_minute_stay_under_the_cores() {
    let busy = reading(Pressure::Normal, 10.0);
    assert_eq!(admits(Some(&busy), &running(1, 5), &limits(4, 16)), Ok(()));
}

#[test]
fn a_job_waits_while_the_projected_load_equals_the_cores() {
    let busy = reading(Pressure::Normal, 10.0);
    assert_eq!(
        admits(Some(&busy), &running(1, 6), &limits(4, 16)),
        Err(Hold::Load {
            projected: 16.0,
            cores: 16
        })
    );
}

#[test]
fn a_job_starts_on_a_high_load_when_nothing_runs() {
    let busy = reading(Pressure::Normal, 40.0);
    assert_eq!(admits(Some(&busy), &running(0, 0), &limits(4, 16)), Ok(()));
}

#[test]
fn the_load_holds_nothing_when_the_core_count_is_unknown() {
    let busy = reading(Pressure::Normal, 40.0);
    let unknown = Limits {
        max_jobs: positive(4),
        cores: None,
    };
    assert_eq!(admits(Some(&busy), &running(1, 0), &unknown), Ok(()));
}

#[test]
fn a_job_waits_while_free_disk_is_under_20_gib() {
    let low = Reading {
        disk: Some(disk(19, 1000)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&low), &running(1, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: 19 * GIB,
            total_bytes: 1000 * GIB,
            cap: None,
        })
    );
}

#[test]
fn a_job_starts_while_free_disk_is_20_gib_and_over_3_percent() {
    let enough = Reading {
        disk: Some(disk(20, 600)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&enough), &running(0, 0), &limits(4, 16)),
        Ok(())
    );
}

#[test]
fn a_job_waits_while_free_disk_is_under_3_percent() {
    let low = Reading {
        disk: Some(disk(29, 1000)),
        ..calm()
    };
    assert!(matches!(
        admits(Some(&low), &running(1, 0), &limits(4, 16)),
        Err(Hold::Disk { cap: None, .. })
    ));
}

#[test]
fn a_job_starts_while_free_disk_is_3_percent() {
    let enough = Reading {
        disk: Some(disk(30, 1000)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&enough), &running(0, 0), &limits(4, 16)),
        Ok(())
    );
}

#[test]
fn graduated_disk_headroom_caps_slots_across_each_tier_on_large_disks() {
    assert_eq!(disk_slot_cap(&disk(19, 500)), Some(0));
    assert_eq!(disk_slot_cap(&disk(20, 500)), Some(1));
    assert_eq!(disk_slot_cap(&disk(34, 500)), Some(1));
    assert_eq!(disk_slot_cap(&disk(35, 500)), Some(2));
    assert_eq!(disk_slot_cap(&disk(49, 500)), Some(2));
    assert_eq!(disk_slot_cap(&disk(50, 500)), Some(3));
    assert_eq!(disk_slot_cap(&disk(64, 500)), Some(3));
    assert_eq!(disk_slot_cap(&disk(65, 500)), None);

    // Tier 1 (< 35 GiB): 1 slot allowed, 2nd held with cap Some(1).
    let tier1 = Reading {
        disk: Some(disk(34, 500)),
        ..calm()
    };
    assert_eq!(admits(Some(&tier1), &running(0, 0), &limits(4, 16)), Ok(()));
    assert_eq!(
        admits(Some(&tier1), &running(1, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: 34 * GIB,
            total_bytes: 500 * GIB,
            cap: Some(1),
        })
    );

    // Tier 2 (35..50 GiB): 2 slots allowed, 3rd held with cap Some(2).
    let tier2 = Reading {
        disk: Some(disk(35, 500)),
        ..calm()
    };
    assert_eq!(admits(Some(&tier2), &running(1, 0), &limits(4, 16)), Ok(()));
    assert_eq!(
        admits(Some(&tier2), &running(2, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: 35 * GIB,
            total_bytes: 500 * GIB,
            cap: Some(2),
        })
    );

    // Tier 3 (50..65 GiB): 3 slots allowed, 4th held with cap Some(3).
    let tier3 = Reading {
        disk: Some(disk(50, 500)),
        ..calm()
    };
    assert_eq!(admits(Some(&tier3), &running(2, 0), &limits(4, 16)), Ok(()));
    assert_eq!(
        admits(Some(&tier3), &running(3, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: 50 * GIB,
            total_bytes: 500 * GIB,
            cap: Some(3),
        })
    );

    // Above 65 GiB: full max_jobs allowed.
    let plenty = Reading {
        disk: Some(disk(65, 500)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&plenty), &running(3, 0), &limits(4, 16)),
        Ok(())
    );
}

#[test]
fn a_small_disk_under_200_gib_skips_graduated_caps_while_keeping_the_critical_floor() {
    // 40 GiB CI runner with 20 GiB free is not throttled by graduated tiers.
    assert_eq!(disk_slot_cap(&disk(20, 40)), None);
    assert_eq!(disk_slot_cap(&disk(20, 199)), None);
    assert_eq!(disk_slot_cap(&disk(20, 200)), Some(1));
    let ci_disk = Reading {
        disk: Some(disk(20, 40)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&ci_disk), &running(3, 0), &limits(4, 16)),
        Ok(())
    );

    // The critical floor still holds on a small disk.
    let ci_critical = Reading {
        disk: Some(disk(19, 40)),
        ..calm()
    };
    assert_eq!(
        admits(Some(&ci_critical), &running(0, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: 19 * GIB,
            total_bytes: 40 * GIB,
            cap: None,
        })
    );
}

#[test]
fn a_zero_size_or_sub_20_gib_filesystem_never_holds_forever_on_the_20_gib_floor() {
    // Zero-block virtual filesystems report total_bytes == 0 and hold nothing.
    let virtual_fs = Reading {
        disk: Some(disk(0, 0)),
        ..calm()
    };
    assert_eq!(disk_slot_cap(&disk(0, 0)), None);
    assert_eq!(
        admits(Some(&virtual_fs), &running(0, 0), &limits(4, 16)),
        Ok(())
    );

    // A 16 GiB Linux volume uses the 3% floor instead of the 20 GiB absolute floor.
    let small_ok = Reading {
        disk: Some(disk(8, 16)),
        ..calm()
    };
    assert_eq!(disk_slot_cap(&disk(8, 16)), None);
    assert_eq!(
        admits(Some(&small_ok), &running(1, 0), &limits(4, 16)),
        Ok(())
    );

    let small_critical = Disk {
        free_bytes: 300 * 1024 * 1024,
        total_bytes: 16 * GIB,
    };
    assert_eq!(disk_slot_cap(&small_critical), Some(0));
    let low = Reading {
        disk: Some(small_critical),
        ..calm()
    };
    assert_eq!(
        admits(Some(&low), &running(0, 0), &limits(4, 16)),
        Err(Hold::Disk {
            free_bytes: small_critical.free_bytes,
            total_bytes: small_critical.total_bytes,
            cap: None,
        })
    );
}

#[test]
fn a_job_waits_on_a_critically_low_disk_even_when_nothing_runs() {
    let full = Reading {
        disk: Some(disk(1, 1000)),
        ..calm()
    };
    assert!(matches!(
        admits(Some(&full), &running(0, 0), &limits(4, 16)),
        Err(Hold::Disk { .. })
    ));
}

#[test]
fn a_job_starts_on_a_disk_with_room_when_nothing_runs_under_pressure() {
    let critical = reading(Pressure::Critical, 40.0);
    assert_eq!(
        admits(Some(&critical), &running(0, 0), &limits(4, 16)),
        Ok(())
    );
}

#[test]
fn an_unreadable_disk_holds_nothing() {
    let unknown = Reading {
        disk: None,
        ..calm()
    };
    assert_eq!(
        admits(Some(&unknown), &running(1, 0), &limits(4, 16)),
        Ok(())
    );
}

#[test]
fn each_job_gets_the_cores_divided_by_max_jobs() {
    assert_eq!(limits(4, 14).parallelism(), Threads::new(3));
}

#[test]
fn each_job_gets_at_least_one_thread() {
    assert_eq!(limits(8, 4).parallelism(), Threads::new(1));
    let unknown = Limits {
        max_jobs: positive(2),
        cores: None,
    };
    assert_eq!(unknown.parallelism(), Threads::new(1));
}

#[test]
fn the_queue_starts_waiting_jobs_in_the_order_they_arrived() {
    let now = std::time::Instant::now();
    let mut queue = Queue::default();
    let first = queue.push("first");
    let second = queue.push("second");
    let third = queue.push("third");
    assert_eq!(
        admitted(&mut queue, Some(&calm()), &limits(2, 16), now),
        [(first, 8), (second, 8)]
    );
    assert_eq!(
        queue.running().copied().collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert_eq!(queue.waiting().copied().collect::<Vec<_>>(), ["third"]);
    assert_eq!(queue.ahead_of(third), Some(0));
    assert_eq!(queue.held(), Some(Hold::Full { max_jobs: 2 }));
}

#[test]
fn the_queue_counts_each_job_started_in_the_last_minute_as_its_parallelism() {
    let start = std::time::Instant::now();
    let mut queue = Queue::default();
    let busy = reading(Pressure::Normal, 9.0);
    let first = queue.push("first");
    let second = queue.push("second");
    // 16 cores and 4 jobs give each job 4 threads. The first job starts
    // because nothing runs. A load of 9 and the first job's 4 project 13,
    // so the second starts, and with both the projection is 17.
    assert_eq!(
        admitted(&mut queue, Some(&busy), &limits(4, 16), start),
        [(first, 4), (second, 4)]
    );
    let third = queue.push("third");
    assert!(admitted(&mut queue, Some(&busy), &limits(4, 16), start).is_empty());
    assert_eq!(
        queue.held(),
        Some(Hold::Load {
            projected: 17.0,
            cores: 16
        })
    );
    let later = start + RECENT + Duration::from_secs(1);
    assert_eq!(
        admitted(&mut queue, Some(&busy), &limits(4, 16), later),
        [(third, 4)]
    );
}

#[test]
fn a_finished_job_no_longer_adds_its_threads_to_the_load() {
    let now = std::time::Instant::now();
    let mut queue = Queue::default();
    let busy = reading(Pressure::Normal, 9.0);
    let first = queue.push("first");
    let second = queue.push("second");
    let third = queue.push("third");
    assert_eq!(
        admitted(&mut queue, Some(&busy), &limits(4, 16), now),
        [(first, 4), (second, 4)]
    );
    assert!(admitted(&mut queue, Some(&busy), &limits(4, 16), now).is_empty());
    queue.remove(first);
    assert_eq!(
        admitted(&mut queue, Some(&busy), &limits(4, 16), now),
        [(third, 4)]
    );
}

#[test]
fn the_queue_starts_the_next_job_when_a_running_job_is_removed() {
    let now = std::time::Instant::now();
    let mut queue = Queue::default();
    let first = queue.push("first");
    let second = queue.push("second");
    assert_eq!(
        admitted(&mut queue, Some(&calm()), &limits(1, 16), now),
        [(first, 16)]
    );
    assert!(admitted(&mut queue, Some(&calm()), &limits(1, 16), now).is_empty());
    assert_eq!(queue.remove(first).map(|(job, _)| job), Some("first"));
    assert_eq!(
        admitted(&mut queue, Some(&calm()), &limits(1, 16), now),
        [(second, 16)]
    );
    assert_eq!(queue.running_job(second), Some(&"second"));
}

#[test]
fn a_removed_waiting_job_never_starts_and_the_jobs_behind_it_move_up() {
    let now = std::time::Instant::now();
    let mut queue = Queue::default();
    let first = queue.push("first");
    let second = queue.push("second");
    let third = queue.push("third");
    admitted(&mut queue, Some(&calm()), &limits(1, 16), now);
    assert_eq!(queue.ahead_of(third), Some(1));
    assert_eq!(queue.remove(second).map(|(job, _)| job), Some("second"));
    assert_eq!(queue.ahead_of(third), Some(0));
    assert_eq!(queue.remove(first).map(|(job, _)| job), Some("first"));
    assert_eq!(
        admitted(&mut queue, Some(&calm()), &limits(1, 16), now),
        [(third, 16)]
    );
}

#[test]
fn the_queue_starts_one_job_under_pressure_when_nothing_runs() {
    let now = std::time::Instant::now();
    let mut queue = Queue::default();
    let first = queue.push("first");
    queue.push("second");
    let warn = reading(Pressure::Warn, 1.0);
    assert_eq!(
        admitted(&mut queue, Some(&warn), &limits(4, 16), now),
        [(first, 4)]
    );
}

#[test]
fn each_hold_says_why_in_one_line() {
    assert_eq!(
        Hold::Full { max_jobs: 2 }.to_string(),
        "the daemon already runs 2 jobs, its most at once"
    );
    assert_eq!(
        Hold::Full { max_jobs: 1 }.to_string(),
        "the daemon already runs 1 job, its most at once"
    );
    assert_eq!(
        Hold::Memory {
            pressure: Pressure::Warn
        }
        .to_string(),
        "memory pressure is warn"
    );
    assert_eq!(
        Hold::Load {
            projected: 18.0,
            cores: 16
        }
        .to_string(),
        "the 1-minute load with the jobs started in the last minute is 18.0, over the 16 cores"
    );
    assert_eq!(
        Hold::Disk {
            free_bytes: 12 * GIB,
            total_bytes: 1000 * GIB,
            cap: None,
        }
        .to_string(),
        "free disk is 12 GiB, 1% of the disk, under 20 GiB or 3%"
    );
    assert_eq!(
        Hold::Disk {
            free_bytes: 40 * GIB,
            total_bytes: 500 * GIB,
            cap: Some(2),
        }
        .to_string(),
        "free disk is 40 GiB, 8% of the disk, capping concurrent jobs at 2"
    );
}

#[test]
fn removing_a_running_job_returns_when_it_started_and_its_threads() {
    let mut queue = Queue::default();
    let limits = limits(2, 16);
    let at = std::time::Instant::now();
    let id = queue.push("job");
    admitted(&mut queue, None, &limits, at);
    assert_eq!(queue.remove(id), Some(("job", Some((at, Threads::new(8))))));
}

#[test]
fn removing_a_waiting_job_returns_no_start() {
    let mut queue = Queue::default();
    let id = queue.push("job");
    assert_eq!(queue.remove(id), Some(("job", None)));
}

#[test]
fn removing_a_job_the_queue_does_not_hold_returns_nothing() {
    let mut queue: Queue<&str> = Queue::default();
    let id = queue.push("job");
    queue.remove(id);
    assert_eq!(queue.remove(id), None);
}

#[test]
fn a_job_started_now_fills_a_place_without_waiting() {
    let mut queue = Queue::default();
    let limits = limits(2, 16);
    let at = std::time::Instant::now();
    queue.start_now("now", Threads::new(8), at, &limits);
    assert_eq!(queue.running().collect::<Vec<_>>(), vec![&"now"]);
    assert_eq!(queue.waiting().count(), 0);
    let second = queue.push("second");
    queue.push("third");
    assert_eq!(admitted(&mut queue, None, &limits, at), [(second, 8)]);
    assert_eq!(queue.held(), Some(Hold::Full { max_jobs: 2 }));
}

#[test]
fn a_job_started_now_past_max_jobs_holds_new_jobs_until_it_leaves() {
    let mut queue = Queue::default();
    let limits = limits(1, 16);
    let at = std::time::Instant::now();
    let first = queue.start_now("first", Threads::new(16), at, &limits);
    let second = queue.start_now("second", Threads::new(16), at, &limits);
    assert_eq!(queue.running().count(), 2);
    let waiting = queue.push("waiting");
    assert!(admitted(&mut queue, None, &limits, at).is_empty());
    assert_eq!(queue.held(), Some(Hold::Full { max_jobs: 1 }));
    queue.remove(first);
    assert!(admitted(&mut queue, None, &limits, at).is_empty());
    assert_eq!(queue.held(), Some(Hold::Full { max_jobs: 1 }));
    // The twin: the same job starts once the last running job has left.
    queue.remove(second);
    assert_eq!(admitted(&mut queue, None, &limits, at), [(waiting, 16)]);
}

#[test]
fn a_job_started_now_counts_at_most_the_threads_of_one_grant() {
    let mut queue = Queue::default();
    let limits = limits(8, 16);
    let busy = reading(Pressure::Normal, 13.0);
    let at = std::time::Instant::now();
    queue.start_now("now", Threads::new(usize::MAX), at, &limits);
    let waiting = queue.push("waiting");
    // A load of 13 and one grant's 2 threads project 15 of 16 cores.
    assert_eq!(
        admitted(&mut queue, Some(&busy), &limits, at),
        [(waiting, 2)]
    );
}

#[test]
fn the_running_jobs_list_their_numbers_and_when_they_started() {
    let mut queue = Queue::default();
    let limits = limits(2, 16);
    let at = std::time::Instant::now();
    let id = queue.push("job");
    admitted(&mut queue, None, &limits, at);
    assert_eq!(
        queue.running_since().collect::<Vec<_>>(),
        vec![(id, &"job", at)]
    );
}

#[test]
fn try_start_grants_when_room_allows_and_refuses_without_queueing_when_held() {
    let mut queue = Queue::default();
    let limits = limits(1, 16);
    let at = std::time::Instant::now();
    let (id, threads) = queue
        .try_start("first", Some(&calm()), &limits, at)
        .expect("room allows the first job");
    assert_eq!(threads, Threads::new(16));
    assert_eq!(queue.running_job(id), Some(&"first"));
    assert_eq!(
        queue.try_start("second", Some(&calm()), &limits, at),
        Err(Hold::Full { max_jobs: 1 })
    );
    assert_eq!(queue.waiting().count(), 0);
    assert_eq!(queue.held(), None);
}

#[test]
fn try_start_does_not_cut_ahead_of_waiting_jobs() {
    let mut queue = Queue::default();
    let limits = limits(2, 16);
    let at = std::time::Instant::now();
    let warn = reading(Pressure::Warn, 1.0);
    queue.push("first");
    queue.push("waiting");
    assert_eq!(admitted(&mut queue, Some(&warn), &limits, at).len(), 1);
    assert_eq!(
        queue.try_start("trying", Some(&calm()), &limits, at),
        Err(Hold::Memory {
            pressure: Pressure::Warn
        })
    );
    assert_eq!(queue.waiting().copied().collect::<Vec<_>>(), ["waiting"]);
}
