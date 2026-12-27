//! Tests of starting a job and reading how it ended.

use std::ffi::OsString;
use std::io::ErrorKind;

use super::{CommandLine, exit_code, run};

fn words(command: &[&str]) -> CommandLine<OsString> {
    CommandLine::from_words(command.iter().map(OsString::from)).expect("a test job has a program")
}

#[test]
fn run_returns_the_exit_code_of_the_job() {
    let status = run(&words(&["sh", "-c", "exit 3"]), &[]).expect("sh starts");
    assert_eq!(exit_code(status), 3);
}

#[test]
fn run_passes_each_argument_as_a_separate_value() {
    let status = run(&words(&["test", "a b", "=", "a b"]), &[]).expect("test starts");
    assert_eq!(exit_code(status), 0);
}

#[test]
fn a_job_that_a_signal_ends_exits_with_128_plus_the_signal() {
    let status = run(&words(&["sh", "-c", "kill -TERM $$"]), &[]).expect("sh starts");
    assert_eq!(exit_code(status), 143);
}

#[test]
fn run_fails_with_not_found_for_a_program_that_does_not_exist() {
    let error = run(&words(&["deadband-test-no-such-program"]), &[]).expect_err("nothing starts");
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn run_adds_the_variables_it_is_given_to_the_jobs_environment() {
    let variables = [("DEADBAND_TEST_VARIABLE", "7".to_owned())];
    let status = run(
        &words(&["sh", "-c", "test \"$DEADBAND_TEST_VARIABLE\" = 7"]),
        &variables,
    )
    .expect("sh starts");
    assert_eq!(exit_code(status), 0);
}

/// Tests of reading which signals this process inherited as ignored.
mod ignored {
    use crate::job::ignored::{ignored_mask, signal_in_mask};

    #[test]
    fn the_sigign_line_of_a_proc_status_text_gives_the_mask() {
        let status = "Name:\tdeadband\nSigBlk:\t0000000000000000\nSigIgn:\t0000000000001001\n";
        assert_eq!(ignored_mask(status), Some(0x1001));
    }

    #[test]
    fn a_status_text_without_a_readable_sigign_line_gives_no_mask() {
        assert_eq!(ignored_mask("Name:\tdeadband\n"), None);
        assert_eq!(ignored_mask("SigIgn:\tnot-hex\n"), None);
    }

    #[test]
    fn bit_n_minus_1_of_the_mask_stands_for_signal_n() {
        assert!(signal_in_mask(0b1, 1));
        assert!(!signal_in_mask(0b1, 2));
        assert!(signal_in_mask(1 << 14, 15));
    }

    #[test]
    fn a_signal_number_outside_the_mask_is_not_held() {
        assert!(!signal_in_mask(u64::MAX, 0));
        assert!(!signal_in_mask(u64::MAX, -1));
        assert!(!signal_in_mask(u64::MAX, 65));
    }
}

/// Tests of passing a signal that the caller sent on to the job. They use
/// SIGALRM and SIGPROF, which nothing else in the test process handles and
/// which are outside the signals that `job::run` passes on, so a `job::run`
/// in another test of the same process does not pass them on to its own
/// job. The test of a job that exits on its own registers SIGWINCH, which
/// no test sends.
mod forwarding {
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::time::Duration;

    use rustix::process::{Signal, getpid, kill_process};

    use crate::job::forward::run_forwarding;
    use crate::job::{CommandLine, exit_code};

    use signal_hook::consts::{SIGALRM as ALRM, SIGPROF as PROF, SIGWINCH as WINCH};

    fn words(command: &[&str]) -> CommandLine<OsString> {
        CommandLine::from_words(command.iter().map(OsString::from))
            .expect("a test job has a program")
    }

    /// Sends `signal` to this process once `ready` exists, from a thread.
    fn send_when_ready(ready: PathBuf, signal: Signal) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let deadline = crumbkit_clock::now() + Duration::from_secs(20);
            while !ready.exists() && crumbkit_clock::now() < deadline {
                std::thread::yield_now();
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "the test plays the caller of deadband run, which sends the signal"
            )]
            let _ = kill_process(getpid(), signal);
        })
    }

    fn ready_file(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("db-fwd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_signal_the_caller_sent_ends_a_sleeping_job_and_the_exit_code_follows_it() {
        let ready = ready_file("end");
        let sender = send_when_ready(ready.clone(), Signal::ALARM);
        let script = format!("touch {}; exec sleep 30", ready.display());
        let started = crumbkit_clock::now();
        let status =
            run_forwarding(&words(&["sh", "-c", &script]), &[], &[ALRM]).expect("sh starts");
        sender.join().expect("sender ends");
        assert_eq!(i32::from(exit_code(status)), 128 + ALRM);
        assert!(crumbkit_clock::since(started) < Duration::from_secs(20));
        let _ = std::fs::remove_file(ready);
    }

    #[test]
    fn the_job_receives_the_signal_unchanged_and_decides_its_own_exit_code() {
        let ready = ready_file("trap");
        let sender = send_when_ready(ready.clone(), Signal::PROF);
        let script = format!(
            "trap 'exit 7' PROF; touch {}; sleep 30 & wait",
            ready.display()
        );
        let status =
            run_forwarding(&words(&["sh", "-c", &script]), &[], &[PROF]).expect("sh starts");
        sender.join().expect("sender ends");
        assert_eq!(exit_code(status), 7);
        let _ = std::fs::remove_file(ready);
    }

    #[test]
    fn a_job_that_exits_on_its_own_is_never_signalled() {
        let status =
            run_forwarding(&words(&["sh", "-c", "exit 3"]), &[], &[WINCH]).expect("sh starts");
        assert_eq!(status.code(), Some(3));
    }

    #[test]
    fn a_program_that_cannot_start_still_fails_with_not_found() {
        let error = run_forwarding(&words(&["deadband-test-no-such-program"]), &[], &[ALRM])
            .expect_err("nothing starts");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}

mod busiest {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use crate::job::CommandLine;
    use crate::job::busiest::{Census, Failed, parse};
    use crate::protocol::OutsideJobs;

    const LIST: &[u8] = b"470.0   123 /usr/libexec/syspolicyd\n 90.5  4567 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n  0.0     1 /sbin/launchd\n";

    fn sh(script: &str) -> CommandLine {
        CommandLine::of(&["/bin/sh", "-c", script])
    }

    #[test]
    fn the_busiest_process_outside_the_jobs_is_named() {
        assert_eq!(
            parse(LIST, &BTreeSet::new()),
            Ok(OutsideJobs::Busy {
                name: "syspolicyd".to_owned(),
                cpu_percent: 470
            })
        );
    }

    #[test]
    fn a_process_in_a_job_tree_is_left_out() {
        assert_eq!(
            parse(LIST, &BTreeSet::from([123])),
            Ok(OutsideJobs::Busy {
                name: "Google Chrome".to_owned(),
                cpu_percent: 90
            })
        );
    }

    #[test]
    fn a_process_under_half_a_core_is_not_named() {
        let list = b" 49.9   123 /usr/libexec/syspolicyd\n";
        assert_eq!(parse(list, &BTreeSet::new()), Ok(OutsideJobs::Quiet));
    }

    #[test]
    fn a_process_at_half_a_core_is_named() {
        let list = b" 50.0   123 /usr/libexec/syspolicyd\n";
        assert_eq!(
            parse(list, &BTreeSet::new()),
            Ok(OutsideJobs::Busy {
                name: "syspolicyd".to_owned(),
                cpu_percent: 50
            })
        );
    }

    #[test]
    fn a_decimal_comma_reads_as_a_decimal_point() {
        let list = b" 75,5   123 /usr/libexec/syspolicyd\n";
        assert!(matches!(
            parse(list, &BTreeSet::new()),
            Ok(OutsideJobs::Busy {
                cpu_percent: 75,
                ..
            })
        ));
    }

    #[test]
    fn output_that_is_not_a_process_list_is_refused() {
        assert!(parse(b"ps: something went wrong\n", &BTreeSet::new()).is_err());
        assert!(parse(b"", &BTreeSet::new()).is_err());
    }

    #[test]
    fn a_control_character_in_a_name_becomes_a_space() {
        let list = b"99.0 123 /tmp/bad\x1b[31mname\n";
        assert_eq!(
            parse(list, &BTreeSet::new()),
            Ok(OutsideJobs::Busy {
                name: "bad [31mname".to_owned(),
                cpu_percent: 99
            })
        );
    }

    #[test]
    fn a_census_reads_the_commands_output() {
        let read = Census::default().read(
            &sh("echo '88.0 77 /bin/busy'"),
            Duration::from_secs(10),
            &BTreeSet::new(),
        );
        assert!(matches!(
            read,
            Ok(OutsideJobs::Busy {
                cpu_percent: 88,
                ..
            })
        ));
    }

    #[test]
    fn a_failing_command_names_no_process() {
        let read = Census::default().read(&sh("exit 3"), Duration::from_secs(10), &BTreeSet::new());
        assert!(matches!(read, Err(Failed::Exit(Some(3)))));
    }

    #[test]
    fn a_command_that_cannot_start_names_no_process() {
        let read = Census::default().read(
            &CommandLine::of(&["/nonexistent/ps"]),
            Duration::from_secs(10),
            &BTreeSet::new(),
        );
        assert!(matches!(read, Err(Failed::Start(_))));
    }

    #[test]
    fn unparsable_output_names_no_process() {
        let read = Census::default().read(
            &sh("echo nonsense"),
            Duration::from_secs(10),
            &BTreeSet::new(),
        );
        assert!(matches!(read, Err(Failed::Unparsable(_))));
    }

    #[test]
    fn a_hung_command_times_out_and_blocks_a_second_run_until_it_exits() {
        let census = Census::default();
        let hung = sh("sleep 1; echo '88.0 77 /bin/busy'");
        let first = census.read(&hung, Duration::from_millis(50), &BTreeSet::new());
        assert!(matches!(first, Err(Failed::TimedOut)));
        let second = census.read(&hung, Duration::from_millis(50), &BTreeSet::new());
        assert!(matches!(second, Err(Failed::Running)));
    }

    #[test]
    fn a_census_whose_thread_cannot_start_names_no_process_and_the_next_run_reads() {
        let census = Census::default();
        let busy = sh("echo '88.0 77 /bin/busy'");
        crate::spawn::refuse("deadband-ps");
        let refused = census.read(&busy, Duration::from_secs(10), &BTreeSet::new());
        crate::spawn::allow();
        assert!(matches!(refused, Err(Failed::Start(_))), "{refused:?}");
        let next = census.read(&busy, Duration::from_secs(10), &BTreeSet::new());
        assert!(matches!(next, Ok(OutsideJobs::Busy { .. })), "{next:?}");
    }
}

mod on_stuck {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use rustix::process::test_kill_process;

    use super::reclaimer::Background;
    use crate::job::CommandLine;
    use crumbkit_process::Cancel;

    use crate::job::on_stuck::{Ended, run};

    fn sh(script: &str) -> CommandLine {
        CommandLine::of(&["/bin/sh", "-c", script])
    }

    #[test]
    fn the_command_receives_its_input_on_standard_input() {
        let ended = run(
            &sh("test \"$(cat)\" = hello"),
            b"hello".to_vec(),
            Duration::from_secs(10),
            &Cancel::new(),
            || panic!("the command runs within its deadline"),
        );
        assert_eq!(ended.expect("sh starts"), Ended::Exited(Some(0)));
    }

    #[test]
    fn a_failing_command_reports_its_exit_code() {
        let ended = run(
            &sh("exit 4"),
            Vec::new(),
            Duration::from_secs(10),
            &Cancel::new(),
            || panic!("the command runs within its deadline"),
        );
        assert_eq!(ended.expect("sh starts"), Ended::Exited(Some(4)));
    }

    #[test]
    fn an_on_stuck_command_past_its_deadline_reports_once_and_is_waited_for() {
        let finished = Background::new();
        let script = format!("sleep 1; touch '{}'", finished.0.display());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let ended = run(
            &sh(&script),
            Vec::new(),
            Duration::from_millis(100),
            &Cancel::new(),
            move || {
                counted.fetch_add(1, Ordering::SeqCst);
            },
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(ended.expect("sh starts"), Ended::TimedOut);
        assert!(
            finished.0.exists(),
            "the command ran to its end without a signal"
        );
    }

    #[test]
    fn an_on_stuck_command_that_leaves_a_process_running_has_it_stopped_when_it_exits() {
        let background = Background::new();
        let script = format!("sleep 600 & echo $! >'{}'; exit 0", background.0.display());
        let started = crumbkit_clock::now();
        let ended = run(
            &sh(&script),
            Vec::new(),
            Duration::from_secs(30),
            &Cancel::new(),
            || panic!("the command exits within its deadline"),
        );
        assert_eq!(ended.expect("sh starts"), Ended::Exited(Some(0)));
        assert!(
            crumbkit_clock::since(started) < Duration::from_secs(5),
            "{:?}",
            crumbkit_clock::since(started)
        );
        let pid = background.pid().expect("the command wrote its sleep's pid");
        // The sleep's new parent reaps it once crumbkit has killed it.
        let gone = crumbkit_clock::now() + Duration::from_secs(5);
        while test_kill_process(pid).is_ok() && crumbkit_clock::now() < gone {
            std::thread::yield_now();
        }
        assert!(
            test_kill_process(pid).is_err(),
            "the sleep that the command left running is still running"
        );
    }

    #[test]
    fn a_cancelled_on_stuck_command_is_stopped_with_its_group() {
        let background = Background::new();
        let script = format!("sleep 600 & echo $! >'{}'; wait", background.0.display());
        let cancel = Cancel::new();
        let cancelling = cancel.clone();
        let file = background.0.clone();
        std::thread::spawn(move || {
            // The shell creates the file before it writes the pid, so the
            // cancel waits for the whole line; a cancel in between would
            // leave the file empty and the sleep's pid unknown.
            while !crate::files::read_to_string(&file).is_ok_and(|text| text.ends_with('\n')) {
                std::thread::yield_now();
            }
            cancelling.cancel();
        });
        let ended = run(
            &sh(&script),
            Vec::new(),
            Duration::from_secs(30),
            &cancel,
            || panic!("the command is stopped within its deadline"),
        );
        assert_eq!(ended.expect("sh starts"), Ended::Stopped);
        let pid = background.pid().expect("the command wrote its sleep's pid");
        let gone = crumbkit_clock::now() + Duration::from_secs(5);
        while test_kill_process(pid).is_ok() && crumbkit_clock::now() < gone {
            std::thread::yield_now();
        }
        assert!(
            test_kill_process(pid).is_err(),
            "the sleep in the cancelled command's group is still running"
        );
    }

    #[test]
    fn a_command_with_a_program_and_arguments_runs_with_each_argument_separate() {
        let command = CommandLine::of(&["test", "a b", "=", "a b"]);
        let ended = run(
            &command,
            Vec::new(),
            Duration::from_secs(10),
            &Cancel::new(),
            || panic!("the command runs within its deadline"),
        );
        assert_eq!(ended.expect("test starts"), Ended::Exited(Some(0)));
    }
}

mod reclaimer {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use rustix::process::{Pid, Signal, kill_process, test_kill_process};

    use crate::job::CommandLine;
    use crate::job::reclaimer::{Ended, delay_reading, run};

    /// A ceiling that no test's reclaimer reaches.
    const CEILING: Duration = Duration::from_secs(60);

    fn sh(script: &str) -> CommandLine {
        CommandLine::of(&["/bin/sh", "-c", script])
    }

    /// The file where a test's background process writes its process ID,
    /// whose drop ends that process, so it never outlives the test.
    pub(super) struct Background(pub(super) PathBuf);

    impl Background {
        pub(super) fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            Self(std::env::temp_dir().join(format!("db-bg-{}-{n}", std::process::id())))
        }

        pub(super) fn pid(&self) -> Option<Pid> {
            let text = crate::files::read_to_string(&self.0).ok()?;
            Pid::from_raw(text.trim().parse().ok()?)
        }
    }

    impl Drop for Background {
        fn drop(&mut self) {
            if let Some(pid) = self.pid() {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the test ends the background sleep that its own script started"
                )]
                let _ = kill_process(pid, Signal::KILL);
            }
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_reclaimer_that_writes_64_kib_and_exits_at_once_yields_its_whole_report_when_reading_runs_late()
     {
        let command = sh("head -c 65536 /dev/zero | tr '\\0' a");
        delay_reading(Duration::from_secs(1));
        let ended = run(
            &command,
            &[],
            Duration::from_secs(30),
            CEILING,
            || {},
            |_, _| {},
        );
        delay_reading(Duration::ZERO);
        let Ended::Exited { code, stdout } = ended.expect("the reclaimer starts and is waited for")
        else {
            panic!("the reclaimer exits within its deadline");
        };
        assert_eq!(code, Some(0));
        assert_eq!(stdout.len(), 65536);
        assert!(stdout.iter().all(|byte| *byte == b'a'));
    }

    #[test]
    fn a_reclaimer_whose_output_is_read_on_time_yields_its_whole_report() {
        let ended = run(
            &sh("echo kept"),
            &[],
            Duration::from_secs(30),
            CEILING,
            || {},
            |_, _| {},
        );
        assert_eq!(
            ended.expect("the reclaimer starts and is waited for"),
            Ended::Exited {
                code: Some(0),
                stdout: b"kept\n".to_vec()
            }
        );
    }

    #[test]
    fn a_background_child_that_holds_stdout_does_not_hold_the_reclaim_after_the_reclaimer_exits() {
        let background = Background::new();
        let script = format!(
            "sleep 60 & echo $! > '{}'; echo kept",
            background.0.display()
        );
        let ended = run(
            &sh(&script),
            &[],
            Duration::from_secs(120),
            CEILING,
            || {},
            |_, _| {},
        )
        .expect("the reclaimer starts and is waited for");
        let pid = background
            .pid()
            .expect("the script wrote the background ID");
        assert!(
            test_kill_process(pid).is_ok(),
            "the reclaim returned only after the background child ended"
        );
        assert_eq!(
            ended,
            Ended::Exited {
                code: Some(0),
                stdout: b"kept\n".to_vec()
            }
        );
    }

    #[test]
    fn a_reclaimer_past_its_deadline_calls_on_timeout_once_and_is_waited_for() {
        let mut calls = 0;
        let ended = run(
            &sh("sleep 0.3"),
            &[],
            Duration::from_millis(20),
            CEILING,
            || {
                calls += 1;
            },
            |_, _| {},
        );
        assert_eq!(calls, 1);
        assert_eq!(
            ended.expect("the reclaimer starts and is waited for"),
            Ended::TimedOut
        );
    }

    #[test]
    fn a_reclaimer_whose_waiting_thread_cannot_start_reports_the_error() {
        crate::spawn::refuse("deadband-reclaimer-wait");
        let ended = run(
            &CommandLine::of(&["true"]),
            &[],
            Duration::from_secs(30),
            CEILING,
            || {},
            |_, _| {},
        );
        crate::spawn::allow();
        assert!(ended.is_err(), "{ended:?}");
    }

    #[test]
    fn a_reclaimer_whose_reading_thread_cannot_start_does_not_start_and_reports_the_error() {
        let started = Background::new();
        let script = format!("touch '{}'", started.0.display());
        crate::spawn::refuse("deadband-reclaimer-read");
        let ended = run(
            &sh(&script),
            &[],
            Duration::from_secs(30),
            CEILING,
            || {},
            |_, _| {},
        );
        crate::spawn::allow();
        assert!(ended.is_err(), "{ended:?}");
        assert!(!started.0.exists(), "the reclaimer started");
    }
}
