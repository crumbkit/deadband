use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::{MOST_LINE_BYTES, fitting, line_bytes, seat, tell};
use crate::admit::{Lane, Threads};
use crate::client::Unasked;
use crate::protocol::{Job, Label};

fn job(command: String) -> Job {
    Job {
        label: Label::new("build"),
        pid: 9,
        command,
        lane: Lane::Normal,
        watched: false,
        cwd: None,
        workspace: None,
        short: None,
        id: None,
        beats: false,
    }
}

#[test]
fn the_line_of_a_job_keeps_to_its_limit_when_json_escapes_the_command() {
    let threads = Threads::new(4);
    for text in ["a", "é", "\"", "\n", "\u{1b}"] {
        let command = text.repeat(100_000);
        let fitted = fitting(job(command.clone()), threads);
        // The line feed that ends the line is one more byte.
        let bytes = line_bytes(&seat(&fitted, threads)) + 1;
        assert!(bytes <= MOST_LINE_BYTES, "{text:?} takes {bytes} bytes");
        assert!(bytes > MOST_LINE_BYTES - 6, "{text:?} takes {bytes} bytes");
        assert!(command.starts_with(&fitted.command));
    }
}

#[test]
fn a_command_that_fits_is_sent_whole() {
    let whole = job("sh -c \"make\"".to_owned());
    assert_eq!(fitting(whole.clone(), Threads::new(4)), whole);
}

#[test]
fn a_daemon_that_does_not_take_the_line_in_time_is_silent() {
    let (mut stream, _daemon) = UnixStream::pair().expect("a pair of sockets");
    stream
        .set_nonblocking(true)
        .expect("a socket that fails when full");
    while stream.write(&[b' '; 1024]).is_ok() {}
    stream.set_nonblocking(false).expect("a socket that waits");
    let within = Duration::from_millis(50);
    let told = tell(
        stream,
        &seat(&job("make".to_owned()), Threads::new(4)),
        within,
    );
    assert!(
        matches!(told, Err(Unasked::Silent { waited }) if waited == within),
        "{told:?}"
    );
}

#[test]
fn a_daemon_that_closed_the_connection_is_closed() {
    let (stream, daemon) = UnixStream::pair().expect("a pair of sockets");
    drop(daemon);
    let job = job("make".to_owned());
    let told = tell(
        stream,
        &seat(&job, Threads::new(4)),
        Duration::from_secs(10),
    );
    assert!(matches!(told, Err(Unasked::Closed)), "{told:?}");
}
