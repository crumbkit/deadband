//! Takes a job's connection into the queue: a job that asks to start, and a
//! job that `deadband run --now` starts immediately. Each connection thread
//! reads the job's working directory before it takes the queue lock, and
//! then waits on the connection for the job's end. [`connection`] reads
//! each connection's first line and serves it. A thread that finds the
//! queue lock poisoned closes its connection, so its client starts its job,
//! and the sampler stops the daemon.

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;

use super::reply::deliver;
use super::{Shared, WRITE_TIMEOUT, Waiter, lock};
use crate::admit::{JobId, Threads};
use crate::name::{short_command, workspace_of};
use crate::protocol::{Exit, Job, Reply, Request, Short, read_line, write_line};

/// Serves one client on `stream`. A client that sends no first line within
/// the settings' `first_line_within` is closed.
pub(super) fn connection(shared: &Shared, stream: UnixStream) {
    let Ok(first_line_within) = lock(shared).map(|state| state.settings.first_line_within) else {
        return;
    };
    let timeouts = stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .and_then(|()| stream.set_read_timeout(Some(first_line_within)));
    if timeouts.is_err() {
        return;
    }
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    match read_line::<Request>(&mut reader) {
        Ok(Some(Request::Ask(request))) => {
            // A granted job may run for hours, so its connection waits for
            // the end without a deadline.
            if stream.set_read_timeout(None).is_ok() {
                if request.try_only {
                    try_ask(shared, stream, &mut reader, request.job);
                } else {
                    ask(shared, stream, &mut reader, request.job);
                }
            }
        }
        Ok(Some(Request::Now { job, threads })) => {
            if stream.set_read_timeout(None).is_ok() {
                start_now(shared, stream, &mut reader, job, threads);
            }
        }
        Ok(Some(Request::Status)) => {
            if let Ok(jobs) = lock(shared).map(|state| state.jobs()) {
                let _ = write_line(&mut &stream, &Reply::Jobs(jobs));
            }
        }
        Ok(Some(Request::Timeline)) => {
            // The write has its timeout and happens after the lock is
            // released, so a client that does not read holds up no job. The
            // fit also runs after the lock is released.
            if let Ok(timeline) =
                lock(shared).map(|state| state.timeline(std::time::Instant::now()))
            {
                let _ = write_line(&mut &stream, &Reply::Timeline(timeline.fit()));
            }
        }
        Ok(Some(Request::Done { .. }) | None) | Err(_) => {}
    }
}

/// Fills `job`'s workspace and short command before taking the queue lock,
/// so the filesystem walk never holds the lock. The workspace that a client
/// names is kept, and the walk fills it only when the client named none.
fn arrive(job: &mut Job) {
    job.short = Some(Short::new(&short_command(&job.command)));
    if job.workspace.is_none() {
        job.workspace = job
            .cwd
            .as_deref()
            .and_then(|cwd| workspace_of(Path::new(cwd)));
    }
}

/// Queues `job` for the client on `stream`, grants it when the admission
/// rule allows, and removes it when the client says it ended, closes the
/// connection, or sends a line the daemon cannot read.
pub(super) fn ask(
    shared: &Shared,
    stream: UnixStream,
    reader: &mut BufReader<UnixStream>,
    mut job: Job,
) {
    let stream = Arc::new(stream);
    arrive(&mut job);
    let queued = std::time::Instant::now();
    let (id, replies) = {
        let Ok(mut state) = lock(shared) else {
            return;
        };
        let id = state.queue.push(Waiter {
            job,
            stream: Arc::clone(&stream),
            queued,
        });
        let mut replies = state.grant();
        if let Some(ahead) = state.queue.ahead_of(id) {
            let held = state.queue.held();
            // A client that cannot take this reply has its connection shut
            // down, which the read in `finish` sees.
            replies.tell(stream, Reply::Queued { ahead, held });
        }
        (id, replies)
    };
    deliver(shared, replies);
    finish(shared, reader, id);
}

/// Tries to start `job` immediately without queueing it. Grants and tracks
/// the job when headroom allows; otherwise replies with [`Reply::Busy`] and
/// closes the connection without adding `job` to the queue.
fn try_ask(shared: &Shared, stream: UnixStream, reader: &mut BufReader<UnixStream>, mut job: Job) {
    let stream = Arc::new(stream);
    arrive(&mut job);
    let now = std::time::Instant::now();
    let (granted_id, replies) = {
        let Ok(mut state) = lock(shared) else {
            return;
        };
        let mut replies = state.grant();
        let limits = state.limits();
        let reading = state.fresh_reading(now).copied();
        match state.queue.try_start(
            Waiter {
                job,
                stream: Arc::clone(&stream),
                queued: now,
            },
            reading.as_ref(),
            &limits,
            now,
        ) {
            Ok((id, threads)) => {
                replies.grant(id, stream, Reply::Granted { threads });
                (Some(id), replies)
            }
            Err(held) => {
                replies.tell(stream, Reply::Busy { held });
                (None, replies)
            }
        }
    };
    deliver(shared, replies);
    if let Some(id) = granted_id {
        finish(shared, reader, id);
    }
}

/// Counts `job` as running immediately on the connection `stream` (used by
/// `deadband run --now`), and removes it when its client says it ended or
/// closes the connection.
fn start_now(
    shared: &Shared,
    stream: UnixStream,
    reader: &mut BufReader<UnixStream>,
    mut job: Job,
    threads: Threads,
) {
    arrive(&mut job);
    let now = std::time::Instant::now();
    let Ok(mut state) = lock(shared) else {
        return;
    };
    let limits = state.limits();
    let id = state.queue.start_now(
        Waiter {
            job,
            stream: Arc::new(stream),
            queued: now,
        },
        threads,
        now,
        &limits,
    );
    drop(state);
    finish(shared, reader, id);
}

/// Waits for the end of the job numbered `id` on its connection, removes
/// the job, and starts the jobs that its place lets start.
fn finish(shared: &Shared, reader: &mut BufReader<UnixStream>, id: JobId) {
    let exit = read_end(reader);
    let Ok(mut state) = lock(shared) else {
        return;
    };
    state.record(id, Some(exit));
    let replies = state.grant();
    drop(state);
    deliver(shared, replies);
}

/// Reads the job's connection until its client says how the job ended. A
/// connection that closes or sends a line the daemon cannot read leaves the
/// end unknown.
fn read_end(reader: &mut BufReader<UnixStream>) -> Exit {
    while let Ok(Some(request)) = read_line::<Request>(reader) {
        if let Request::Done { exit_code, signal } = request {
            return Exit::reported(exit_code, signal);
        }
    }
    Exit::Lost
}
