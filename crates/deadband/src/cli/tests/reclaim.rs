//! The plan's acceptance checks of reclaiming: the daemon runs the
//! reclaimer of its config file under memory pressure, and `deadband
//! status --json` shows the reclaim. `deadband daemon` reads the file.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use crumbkit::Sink;

use super::{REPLY_WITHIN, Test, ask};
use crate::admit::{GIB, Threads};
use crate::cli::{Machine, run_to};
use crate::daemon::{Settings, bind, serve};
use crate::probe::{Disk, Pressure, Probe, Sample, Unreadable};
use crate::protocol::Reply;
use crate::reclaim::tests::Left;
use crate::reclaim::{CONFIG_FILE, Config};

/// A probe whose memory pressure is always warn, the test hook that forces
/// the daemon to reclaim.
#[derive(Clone)]
struct Warn;

impl Probe for Warn {
    fn sample(&self) -> Result<Sample, Unreadable> {
        Ok(Sample {
            load_1m: 1.0,
            memory_pressure: Pressure::Warn,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        })
    }

    fn disk(&self, _path: &Path) -> std::io::Result<Disk> {
        Ok(Disk {
            free_bytes: 500 * GIB,
            total_bytes: 1000 * GIB,
        })
    }
}

/// A configuration directory with a `config.toml` that names one
/// reclaimer, a shell script that appends its arguments to `calls` and
/// runs `body`. It is removed when the test ends.
struct Reclaimer(PathBuf);

impl Reclaimer {
    fn with(timeout: &str, body: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let directory = std::env::temp_dir().join(format!("db-reclaim-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the directory is made");
        let script = directory.join("reclaimer.sh");
        let calls = directory.join("calls");
        let config = format!(
            "reclaim_after = \"10s\"\nreclaim_timeout = \"{timeout}\"\n\n\
             [[reclaim]]\nname = \"workspaces\"\ncommand = [\"/bin/sh\", \"{}\"]\n",
            script.display()
        );
        #[expect(
            clippy::disallowed_methods,
            reason = "the test writes the config file and the script a person would write"
        )]
        {
            std::fs::write(
                &script,
                format!("echo \"$*\" >> '{}'\n{body}\n", calls.display()),
            )
            .expect("the script writes");
            std::fs::write(directory.join("config.toml"), config).expect("the config writes");
        }
        Self(directory)
    }

    /// A configuration directory whose `config.toml` starts with `keys`
    /// and names one reclaimer that runs `program`. A relative `program`
    /// is a path under the directory, where no file exists.
    fn with_command(program: &str, keys: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let directory =
            std::env::temp_dir().join(format!("db-reclaim-cmd-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the directory is made");
        let program = directory.join(program);
        let config = format!(
            "reclaim_after = \"10s\"\n{keys}\n[[reclaim]]\nname = \"workspaces\"\ncommand = [\"{}\"]\n",
            program.display()
        );
        #[expect(
            clippy::disallowed_methods,
            reason = "the test writes the config file a person would write"
        )]
        std::fs::write(directory.join("config.toml"), config).expect("the config writes");
        Self(directory)
    }

    fn calls(&self) -> String {
        crate::files::read_to_string(self.0.join("calls")).unwrap_or_default()
    }
}

impl Drop for Reclaimer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts `deadband daemon` on the test's machine in a thread, as the
/// command line would, and waits until it answers.
fn start_daemon_command(test: &Test<Warn>) {
    let machine = Machine {
        probe: Warn,
        socket: test.machine.socket.clone(),
        socket_directory: None,
        log: test.machine.log.clone(),
        cores: test.machine.cores,
        environment: test.machine.environment.clone(),
        service: None,
    };
    thread::spawn(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_to(
            &mut Sink::new(&mut out, &mut err),
            &machine,
            ["deadband", "daemon", "--max-jobs", "2"],
        )
    });
    wait_for_daemon(test);
}

/// How long memory stays short before the test daemon reclaims. The config
/// file refuses less than 10 seconds, so the test sets it after reading the
/// file.
const TEST_AFTER: Duration = Duration::from_millis(50);

/// Starts a daemon on the test's machine with the reclaimers of the
/// config file in `reclaimer`, which reclaims after [`TEST_AFTER`], and
/// waits until it answers.
fn start_daemon(test: &Test<Warn>, reclaimer: &Reclaimer) {
    let bound = bind(&test.machine.socket).expect("the test socket binds");
    let log = Arc::clone(&test.machine.log);
    let mut config = Config::load(&reclaimer.0.join(CONFIG_FILE)).expect("the config reads");
    config.after = TEST_AFTER;
    thread::spawn(move || {
        let bound = bound;
        let max_jobs = NonZeroUsize::new(2).expect("positive");
        let mut settings = Settings::new(max_jobs, NonZeroUsize::new(4), None, None);
        settings.reclaim = config;
        serve(&bound, Warn, settings, &log)
    });
    wait_for_daemon(test);
}

/// Waits until the daemon on the test's socket answers.
fn wait_for_daemon(test: &Test<Warn>) {
    let deadline = crumbkit_clock::now() + REPLY_WITHIN;
    while crate::client::jobs(&test.machine.socket, REPLY_WITHIN).is_err() {
        assert!(crumbkit_clock::now() < deadline, "the daemon answers");
        thread::yield_now();
    }
}

/// Asks for `deadband status --json` until `done` holds for its output, or
/// fails after [`REPLY_WITHIN`].
fn status_until(test: &Test<Warn>, done: impl Fn(&str) -> bool) -> String {
    let deadline = crumbkit_clock::now() + REPLY_WITHIN;
    loop {
        let (code, out, err) = test.run(&["status", "--json"]);
        assert_eq!(code, 0, "{err}");
        if done(&out) {
            return out;
        }
        assert!(crumbkit_clock::now() < deadline, "{out}\n{}", test.log());
    }
}

#[test]
fn under_warn_pressure_the_daemon_runs_the_reclaimer_dry_then_for_real_and_status_shows_it() {
    let reclaimer = Reclaimer::with(
        "10s",
        r#"echo '{"data":[{"name":"idle-one","state":"stopped","freed":5368709120}]}'"#,
    );
    let test = Test::new(Warn);
    start_daemon(&test, &reclaimer);
    let out = status_until(&test, |out| out.contains(r#""freed_bytes":5368709120"#));
    assert!(out.contains(r#""reclaimer":"workspaces""#), "{out}");
    assert!(out.contains(r#""need":"memory=4G""#), "{out}");
    assert!(out.contains(r#""failed":null"#), "{out}");
    let calls = reclaimer.calls();
    assert!(
        calls.starts_with("--need memory=4G --dry-run\n--need memory=4G\n"),
        "{calls}"
    );
    let log = test.log();
    assert!(
        log.contains("the reclaimer workspaces would free 5 GiB for memory=4G: idle-one"),
        "{log}"
    );
}

#[test]
fn a_reclaimer_that_exits_1_with_a_failed_item_frees_memory_and_status_names_the_item() {
    let reclaimer = Reclaimer::with(
        "10s",
        r#"echo '{"data":[{"name":"idle-one","state":"stopped","freed":2147483648}],"failures":[{"key":"triage","code":"mxv::workspace::busy"}]}'
exit 1"#,
    );
    let test = Test::new(Warn);
    start_daemon(&test, &reclaimer);
    let out = status_until(&test, |out| out.contains(r#""freed_bytes":2147483648"#));
    assert!(out.contains(r#""failed":null"#), "{out}");
    assert!(
        out.contains(r#""failures":[{"key":"triage","code":"mxv::workspace::busy"}]"#),
        "{out}"
    );
    let (code, text, err) = test.run(&["status"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        text.contains(", freed 2 GiB, 1 item failed: triage (mxv::workspace::busy)\n"),
        "{text}"
    );
}

#[test]
fn a_reclaimer_that_runs_past_its_timeout_is_logged_and_admission_continues() {
    let reclaimer = Reclaimer::with("100ms", "exec sleep 0.4");
    let test = Test::new(Warn);
    start_daemon(&test, &reclaimer);
    let out = status_until(&test, |out| out.contains("ran past its timeout"));
    assert!(out.contains(r#""reclaimer":"workspaces""#), "{out}");
    let log = test.log();
    assert!(
        log.contains("deadband: the reclaimer workspaces ran past its timeout of 100ms"),
        "{log}"
    );
    let (_job, reply) = ask(&test.machine.socket, "build");
    assert_eq!(
        reply,
        Reply::Granted {
            threads: Threads::new(2)
        }
    );
}

#[test]
fn a_reclaimer_past_its_ceiling_shows_as_failed_and_no_reclaim_in_progress() {
    // Only the first run hangs, so a later reclaim ends at once and leaves
    // no second process behind.
    let reclaimer = Reclaimer::with(
        "20ms",
        "d=\"$(dirname \"$0\")\"\n\
         if [ ! -e \"$d/hung\" ]; then : > \"$d/hung\"; echo $$ > \"$d/pid\"; exec sleep 30; fi\n\
         echo '{\"data\":[]}'",
    );
    let left = Left::new(&[&reclaimer.0.join("pid")]);
    let test = Test::new(Warn);
    start_daemon(&test, &reclaimer);
    let out = status_until(&test, |out| {
        out.contains("ran past its ceiling of 200ms") && out.contains(r#""reclaiming":null"#)
    });
    assert!(out.contains(r#""reclaimer":"workspaces""#), "{out}");
    assert!(left.alive(0), "deadband never ends a reclaimer");
}

#[test]
fn the_daemon_command_reads_its_reclaimers_from_the_config_file() {
    let reclaimer = Reclaimer::with("10s", "exit 0");
    let mut test = Test::new(Warn);
    test.machine.environment.config = Some(reclaimer.0.clone());
    start_daemon_command(&test);
    let log = test.log();
    assert!(
        log.contains("the daemon asks workspaces to reclaim when memory or disk runs short"),
        "{log}"
    );
}

#[test]
fn the_daemon_command_runs_no_reclaimer_and_says_why_when_its_config_is_refused() {
    let reclaimer = Reclaimer::with("0s", "exit 0");
    let mut test = Test::new(Warn);
    test.machine.environment.config = Some(reclaimer.0.clone());
    start_daemon_command(&test);
    let log = test.log();
    assert!(
        log.contains("reclaim_timeout is 0")
            && log.contains("so the daemon runs no reclaimer and no on_stuck command"),
        "{log}"
    );
}

#[test]
fn a_reclaimer_whose_program_is_missing_fails_and_status_names_the_program() {
    let reclaimer = Reclaimer::with_command("missing/mxv", "");
    let program = reclaimer.0.join("missing/mxv");
    let test = Test::new(Warn);
    start_daemon(&test, &reclaimer);
    let out = status_until(&test, |out| out.contains("could not start"));
    let expected = format!(
        "could not start {}: No such file or directory",
        program.display()
    );
    assert!(out.contains(&expected), "{out}");
    let (_job, reply) = ask(&test.machine.socket, "build");
    assert_eq!(
        reply,
        Reply::Granted {
            threads: Threads::new(2)
        }
    );
}

#[test]
fn the_daemon_says_at_start_that_a_reclaimer_names_a_program_that_does_not_exist() {
    let reclaimer = Reclaimer::with_command("missing/mxv", "");
    let program = reclaimer.0.join("missing/mxv");
    let mut test = Test::new(Warn);
    test.machine.environment.config = Some(reclaimer.0.clone());
    start_daemon_command(&test);
    let log = test.log();
    let expected = format!(
        "the reclaimer workspaces names {}, which does not exist, so each reclaim it is asked for fails until a program is installed there",
        program.display()
    );
    assert!(log.contains(&expected), "{log}");
}

#[test]
fn the_daemon_says_nothing_about_a_reclaimer_whose_program_exists() {
    let reclaimer = Reclaimer::with("10s", "exit 0");
    let mut test = Test::new(Warn);
    test.machine.environment.config = Some(reclaimer.0.clone());
    start_daemon_command(&test);
    let log = test.log();
    assert!(!log.contains("which does not exist"), "{log}");
    assert!(!log.contains("is not an absolute path"), "{log}");
}

#[test]
fn an_on_stuck_command_whose_program_is_missing_is_named_in_the_log() {
    let reclaimer = Reclaimer::with_command("/bin/sh", "on_stuck = [\"/nonexistent/notify\"]\n");
    let mut test = Test::new(Warn);
    test.machine.environment.config = Some(reclaimer.0.clone());
    start_daemon_command(&test);
    let log = test.log();
    assert!(
        log.contains(
            "the on_stuck command names /nonexistent/notify, which does not exist, so it fails each time a job becomes stuck until a program is installed there"
        ),
        "{log}"
    );
}
