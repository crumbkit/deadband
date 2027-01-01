//! Tests of admission against no daemon and against scripted daemons.

use std::io::BufReader;
use std::net::Shutdown;
use std::num::NonZeroUsize;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{Admitted, Asked, admit, admit_try, start_now};
use crate::admit::{Hold, Threads};
use crate::environment::{Environment, HELD};
use crate::protocol::{Ask, Label, Reply, Request, read_line, write_line};
use crate::testing::{TestSocket, socket_path};
use crate::throttle::{NORMAL_NICE, own_priority};

/// How long a test waits for a scripted daemon to hear from the client.
const WAIT: Duration = Duration::from_secs(10);

/// Starts a daemon on a new socket that reads one request, writes
/// `replies`, and then sends each further request it reads to the returned
/// receiver until the client closes the connection.
fn scripted(replies: Vec<Reply>) -> (TestSocket, mpsc::Receiver<Request>) {
    let path = socket_path();
    let listener = UnixListener::bind(&path).expect("the test socket binds");
    let (sender, received) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("the client connects");
        let mut reader = BufReader::new(stream.try_clone().expect("the stream clones"));
        let first: Request = read_line(&mut reader).expect("reads").expect("a request");
        sender.send(first).expect("the test receives");
        for reply in &replies {
            write_line(&mut stream, reply).expect("the reply writes");
        }
        while let Ok(Some(request)) = read_line::<Request>(&mut reader) {
            sender.send(request).expect("the test receives");
        }
    });
    (path, received)
}

/// Starts a daemon on a new socket that accepts one client, reads its
/// request and then closes the connection without an answer.
fn closing() -> TestSocket {
    let path = socket_path();
    let listener = UnixListener::bind(&path).expect("the test socket binds");
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("the client connects");
        let mut reader = BufReader::new(stream.try_clone().expect("the stream clones"));
        let _ = read_line::<Request>(&mut reader);
        stream.shutdown(Shutdown::Both).expect("the stream closes");
    });
    path
}

fn cores(count: usize) -> Option<NonZeroUsize> {
    NonZeroUsize::new(count)
}

/// Admits a job labelled `build` with 8 cores, returning what `admit`
/// reported.
fn admitted(socket: &Path, environment: &Environment) -> (Admitted, Vec<String>) {
    let asked = Asked {
        socket,
        environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let mut lines = Vec::new();
    let result = admit(&asked, &mut |line: &str| lines.push(line.to_owned()));
    (result, lines)
}

/// The variables of a job with `jobs` threads that the daemon did not grant.
fn capped(jobs: usize) -> Vec<(&'static str, String)> {
    Environment::default().job_variables(jobs, false)
}

#[test]
fn admit_with_a_grant_holds_the_lease_and_gives_the_granted_threads() {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(3),
    }]);
    let environment = Environment::default();
    let (result, lines) = admitted(&socket, &environment);
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(result.variables(), environment.job_variables(3, true));
    assert!(result.variables().iter().any(|(name, _)| *name == HELD));
    let Request::Ask(Ask { job, try_only }) =
        received.recv_timeout(WAIT).expect("the daemon was asked")
    else {
        panic!("the first request was not an ask");
    };
    assert!(!try_only);
    assert_eq!(job.label.as_str(), "build");
    assert_eq!(job.command, "make all");
    assert_eq!(job.pid, std::process::id());
}

#[test]
fn admit_sends_the_working_directory_of_the_environment() {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(3),
    }]);
    let environment = Environment {
        cwd: Some("/work/repo".into()),
        ..Environment::default()
    };
    let (_result, _) = admitted(&socket, &environment);
    let Request::Ask(Ask { job, .. }) = received.recv_timeout(WAIT).expect("the daemon was asked")
    else {
        panic!("the first request was not an ask");
    };
    assert_eq!(job.cwd.as_deref(), Some("/work/repo"));
}

#[test]
fn admit_without_a_working_directory_sends_none() {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(3),
    }]);
    let (_result, _) = admitted(&socket, &Environment::default());
    let Request::Ask(Ask { job, .. }) = received.recv_timeout(WAIT).expect("the daemon was asked")
    else {
        panic!("the first request was not an ask");
    };
    assert_eq!(job.cwd, None);
}

#[test]
fn end_tells_the_daemon_the_exit_code_of_a_granted_job() {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(2),
    }]);
    let (result, _) = admitted(&socket, &Environment::default());
    let _ = received.recv_timeout(WAIT).expect("the ask arrives");
    result.end(Some(7));
    assert_eq!(
        received.recv_timeout(WAIT).expect("the daemon is told"),
        Request::Done {
            exit_code: Some(7),
            signal: None,
        }
    );
}

#[test]
fn end_status_tells_the_daemon_the_signal_that_ended_a_granted_job() {
    use std::os::unix::process::ExitStatusExt;
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(2),
    }]);
    let (result, _) = admitted(&socket, &Environment::default());
    let _ = received.recv_timeout(WAIT).expect("the ask arrives");
    result.end_status(std::process::ExitStatus::from_raw(15));
    assert_eq!(
        received.recv_timeout(WAIT).expect("the daemon is told"),
        Request::Done {
            exit_code: None,
            signal: Some(15),
        }
    );
}

#[test]
fn end_status_without_a_lease_tells_nobody_and_returns() {
    use std::os::unix::process::ExitStatusExt;
    let socket = socket_path();
    let (result, _) = admitted(&socket, &Environment::default());
    result.end_status(std::process::ExitStatus::from_raw(0));
}

#[test]
fn end_without_a_lease_tells_nobody_and_returns() {
    let socket = socket_path();
    let (result, _) = admitted(&socket, &Environment::default());
    result.end(Some(0));
    let environment = Environment {
        held: true,
        ..Environment::default()
    };
    let (result, _) = admitted(&socket, &environment);
    result.end(None);
}

#[test]
fn admit_that_queues_reports_the_wait_and_then_holds_the_grant() {
    let (socket, _received) = scripted(vec![
        Reply::Queued {
            ahead: 2,
            held: None,
        },
        Reply::Granted {
            threads: Threads::new(2),
        },
    ]);
    let environment = Environment::default();
    let (result, lines) = admitted(&socket, &environment);
    assert_eq!(
        lines,
        ["the job waits for headroom, and 2 jobs wait ahead of it"]
    );
    assert_eq!(result.variables(), environment.job_variables(2, true));
}

#[test]
fn admit_without_a_daemon_starts_the_job_with_capped_threads_and_says_why() {
    let socket = socket_path();
    let (result, lines) = admitted(&socket, &Environment::default());
    assert_eq!(
        lines,
        [format!(
            "the daemon is not running (nothing listens on {}), so the job starts now",
            socket.display()
        )]
    );
    // Eight cores and a default of two jobs give four threads.
    assert_eq!(result.variables(), capped(4));
    assert!(result.variables().iter().all(|(name, _)| *name != HELD));
}

#[test]
fn admit_starts_the_job_when_the_daemon_closes_the_connection() {
    let socket = closing();
    let (result, lines) = admitted(&socket, &Environment::default());
    assert_eq!(
        lines,
        ["the daemon closed the connection before it started the job, so the job starts now"]
    );
    assert_eq!(result.variables(), capped(4));
}

#[test]
fn admit_starts_the_job_when_the_daemon_answers_with_something_else() {
    let (socket, _received) = scripted(vec![Reply::Jobs(crate::protocol::Jobs {
        max_jobs: 1,
        running: Vec::new(),
        waiting: Vec::new(),
        held: None,
    })]);
    let (result, lines) = admitted(&socket, &Environment::default());
    let [line] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert!(
        line.starts_with("the daemon's answer could not be read: "),
        "{line}"
    );
    assert!(line.ends_with(", so the job starts now"), "{line}");
    assert_eq!(result.variables(), capped(4));
}

#[test]
fn admit_starts_the_job_when_the_daemon_does_not_answer_in_time() {
    let path = socket_path();
    let listener = UnixListener::bind(&path).expect("the test socket binds");
    let (result, lines) = admitted(&path, &Environment::default());
    assert_eq!(
        lines,
        ["the daemon did not answer within 2000 ms, so the job starts now"]
    );
    assert_eq!(result.variables(), capped(4));
    drop(listener);
}

#[test]
fn admit_starts_the_job_when_the_socket_cannot_be_reached() {
    // A path longer than a socket address holds cannot be connected to.
    let long = PathBuf::from(format!("/tmp/{}", "x".repeat(200)));
    let (result, lines) = admitted(&long, &Environment::default());
    let [line] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert!(line.ends_with(", so the job starts now"), "{line}");
    assert!(line.contains("could not be reached"), "{line}");
    assert_eq!(result.variables(), capped(4));
}

/// Asserts that `admit` asked nothing, reported nothing and returned no
/// lease or variables, with a daemon on `socket` that would have seen the
/// client.
fn assert_asks_nothing(environment: &Environment) {
    let socket = socket_path();
    let listener = UnixListener::bind(&socket).expect("the test socket binds");
    listener.set_nonblocking(true).expect("the listener is set");
    let (result, lines) = admitted(&socket, environment);
    assert!(lines.is_empty(), "{lines:?}");
    assert!(result.variables().is_empty());
    let contacted = listener.accept();
    assert!(
        matches!(&contacted, Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "the daemon was contacted: {contacted:?}"
    );
    result.end(Some(0));
}

#[test]
fn admit_inside_a_granted_job_asks_nothing() {
    assert_asks_nothing(&Environment {
        held: true,
        ..Environment::default()
    });
}

#[test]
fn admit_with_bypass_asks_nothing() {
    assert_asks_nothing(&Environment {
        bypass: true,
        ..Environment::default()
    });
}

/// Starts a job now on `socket` with `command` as its command text, and
/// returns it with the lines that it reported.
fn started_now(socket: &Path, command: &str) -> (Admitted, Vec<String>) {
    let environment = Environment::default();
    let asked = Asked {
        socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command,
        workspace: None,
    };
    let mut lines = Vec::new();
    let admitted = start_now(&asked, &mut |line: &str| lines.push(line.to_owned()));
    (admitted, lines)
}

#[test]
fn start_now_tells_a_daemon_that_never_answers_that_the_job_runs_and_asks_nothing() {
    let (socket, received) = scripted(Vec::new());
    let (result, lines) = started_now(&socket, "make all");
    assert!(lines.is_empty(), "{lines:?}");
    // The default of 8 cores is 2 jobs with 4 threads each.
    let told = received.recv_timeout(WAIT).expect("a request");
    let Request::Now { job, threads } = told else {
        panic!("start_now sent {told:?}");
    };
    assert_eq!(job.label, Label::new("build"));
    assert_eq!(threads, Threads::new(4));
    assert!(result.variables().contains(&(HELD, "1".to_owned())));
    assert!(
        result
            .variables()
            .contains(&("CARGO_BUILD_JOBS", "4".to_owned()))
    );

    result.end(Some(3));
    let ended = received.recv_timeout(WAIT).expect("the end");
    assert!(
        matches!(
            ended,
            Request::Done {
                exit_code: Some(3),
                ..
            }
        ),
        "{ended:?}"
    );
}

#[test]
fn start_now_without_a_daemon_starts_the_job_and_says_that_no_daemon_counts_it() {
    let socket = socket_path();
    let (result, lines) = started_now(&socket, "make all");
    let [line] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert!(
        line.starts_with("the daemon is not running")
            && line.ends_with(", so no daemon counts the job"),
        "{line}"
    );
    assert!(result.variables().contains(&(HELD, "1".to_owned())));
}

#[test]
fn start_now_sends_the_daemon_a_long_command_cut_on_a_character_boundary() {
    let (socket, received) = scripted(Vec::new());
    let (result, _) = started_now(&socket, &format!("a{}", "é".repeat(100_000)));
    let told = received.recv_timeout(WAIT).expect("a request");
    let Request::Now { job, .. } = told else {
        panic!("start_now sent {told:?}");
    };
    // The command starts with one byte and goes on in characters of two.
    assert_eq!(job.command.len() % 2, 1);
    assert!((4096..8192).contains(&job.command.len()));
    drop(result);
}

#[test]
fn lower_priority_lowers_the_calling_process_to_nice_5() {
    let socket = socket_path();
    let (result, _) = admitted(&socket, &Environment::default());
    let mut lines = Vec::new();
    result.lower_priority(&mut |line: &str| lines.push(line.to_owned()));
    assert!(lines.is_empty(), "{lines:?}");
    assert!(own_priority().expect("the priority reads") >= NORMAL_NICE);
}

#[test]
fn lower_priority_when_unasked_leaves_the_priority_alone() {
    let before = own_priority().expect("the priority reads");
    let environment = Environment {
        held: true,
        ..Environment::default()
    };
    let socket = socket_path();
    let (result, _) = admitted(&socket, &environment);
    let mut lines = Vec::new();
    result.lower_priority(&mut |line: &str| lines.push(line.to_owned()));
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(own_priority().expect("the priority reads"), before);
}

/// Admits a job that names `workspace` on a scripted daemon that grants
/// it, and returns the job the daemon received.
fn asked_in(workspace: Option<&str>) -> Request {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(2),
    }]);
    let environment = Environment::default();
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace,
    };
    let admitted = admit(&asked, &mut |_: &str| {});
    drop(admitted);
    received
        .recv_timeout(Duration::from_secs(10))
        .expect("a request")
}

#[test]
fn a_caller_that_names_a_workspace_sends_it_with_the_job() {
    let request = asked_in(Some("triage"));
    let Request::Ask(Ask { job, .. }) = request else {
        panic!("admit sent {request:?}");
    };
    assert_eq!(job.workspace, Some(Label::new("triage")));
    assert_eq!(job.short, None);
}

#[test]
fn a_caller_that_names_no_workspace_sends_none_and_leaves_it_to_the_daemon() {
    let request = asked_in(None);
    assert!(matches!(request, Request::Ask(Ask { job, .. }) if job.workspace.is_none()));
}

#[test]
fn admit_try_grants_a_lease_and_sets_try_only_on_the_wire() {
    let (socket, received) = scripted(vec![Reply::Granted {
        threads: Threads::new(3),
    }]);
    let environment = Environment::default();
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let mut lines = Vec::new();
    let result = admit_try(&asked, &mut |line: &str| lines.push(line.to_owned()))
        .expect("the daemon granted the job");
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(result.variables(), environment.job_variables(3, true));
    let Request::Ask(Ask { job, try_only }) =
        received.recv_timeout(WAIT).expect("the daemon was asked")
    else {
        panic!("admit_try did not send Ask");
    };
    assert!(try_only);
    assert_eq!(job.label.as_str(), "build");
}

#[test]
fn admit_try_returns_err_with_the_hold_when_the_daemon_answers_busy() {
    let hold = Hold::Full { max_jobs: 2 };
    let (socket, _received) = scripted(vec![Reply::Busy { held: hold }]);
    let environment = Environment::default();
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let mut lines = Vec::new();
    let err = admit_try(&asked, &mut |line: &str| lines.push(line.to_owned()))
        .expect_err("the daemon refused the try ask");
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(err, Some(hold));
}

#[test]
fn admit_try_treats_a_queued_reply_from_an_older_daemon_as_busy() {
    let hold = Hold::Full { max_jobs: 1 };
    let (socket, _received) = scripted(vec![Reply::Queued {
        ahead: 0,
        held: Some(hold),
    }]);
    let environment = Environment::default();
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let err = admit_try(&asked, &mut |_: &str| {}).expect_err("an older daemon's queue is busy");
    assert_eq!(err, Some(hold));
}

#[test]
fn admit_try_fails_open_when_the_daemon_is_not_running() {
    let socket = socket_path();
    let environment = Environment::default();
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let mut lines = Vec::new();
    let result = admit_try(&asked, &mut |line: &str| lines.push(line.to_owned()))
        .expect("missing daemon fails open");
    assert_eq!(
        lines,
        [format!(
            "the daemon is not running (nothing listens on {}), so the job starts now",
            socket.display()
        )]
    );
    assert_eq!(result.variables(), capped(4));
}

#[test]
fn admit_try_inside_a_held_job_asks_nothing() {
    let socket = socket_path();
    let environment = Environment {
        held: true,
        ..Environment::default()
    };
    let asked = Asked {
        socket: &socket,
        environment: &environment,
        cores: cores(8),
        label: "build",
        command: "make all",
        workspace: None,
    };
    let mut lines = Vec::new();
    let result = admit_try(&asked, &mut |line: &str| lines.push(line.to_owned()))
        .expect("held job asks nothing");
    assert!(lines.is_empty(), "{lines:?}");
    assert!(result.variables().is_empty());
}
