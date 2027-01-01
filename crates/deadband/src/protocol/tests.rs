//! Tests of the messages and their JSON lines.

use std::io::{BufReader, ErrorKind};
use std::path::Path;

use serde::Deserialize;

use super::{
    Ago, Ask, Exit, Job, JobRecord, JobState, Jobs, LABEL_BYTES, Label, MAX_CWD, MAX_LINE, Reply,
    Request, SHORT_BYTES, Short, Timeline, job_cwd, read_line, write_line,
};
use crate::admit::{Hold, JobId, Threads};

/// A job that the tests send.
fn job() -> Job {
    Job {
        label: Label::new("tests"),
        pid: 42,
        command: "cargo nextest run".to_owned(),
        cwd: None,
        workspace: None,
        short: None,
        id: None,
    }
}

#[test]
fn a_job_with_a_workspace_and_a_short_command_reads_back_as_itself() {
    let shown = Job {
        workspace: Some(Label::new("triage")),
        short: Some(Short::new("cargo nextest run")),
        ..job()
    };
    let text = line(&Request::Ask(Ask::blocking(shown.clone())));
    assert!(
        text.contains(r#""workspace":"triage","short":"cargo nextest run""#),
        "{text}"
    );
    assert_eq!(
        read_line::<Request>(&mut BufReader::new(text.as_bytes())).expect("reads"),
        Some(Request::Ask(Ask::blocking(shown)))
    );
}

#[test]
fn an_empty_short_command_is_sent_so_a_client_tells_it_from_an_older_daemon() {
    let shown = Job {
        short: Some(Short::new("")),
        ..job()
    };
    assert!(line(&shown).contains(r#""short":"""#), "{}", line(&shown));
}

#[test]
fn a_job_from_an_older_peer_reads_with_no_workspace_or_short_command() {
    let text = "{\"label\":\"tests\",\"pid\":42,\"command\":\"make\"}\n";
    let read: Job = read_line(&mut BufReader::new(text.as_bytes()))
        .expect("reads")
        .expect("a job");
    assert_eq!(read.workspace, None);
    assert_eq!(read.short, None);
}

#[test]
fn a_workspace_and_a_short_command_read_from_a_bad_peer_lose_their_control_characters() {
    let text = "{\"label\":\"a\",\"pid\":1,\"command\":\"x\",\"workspace\":\"w\\u001b[2J\",\"short\":\"s\\u001b]0;\"}\n";
    let read: Job = read_line(&mut BufReader::new(text.as_bytes()))
        .expect("reads")
        .expect("a job");
    assert_eq!(read.workspace, Some(Label::new("w [2J")));
    assert_eq!(
        read.short.map(|short| short.as_str().to_owned()).as_deref(),
        Some("s ]0;")
    );
}

#[test]
fn a_short_command_is_cut_to_its_limit_on_a_character_boundary() {
    let short = Short::new(&format!("{}é", "a".repeat(SHORT_BYTES - 1)));
    assert_eq!(short.as_str(), "a".repeat(SHORT_BYTES - 1));
}

/// Returns `message` as the line that `write_line` writes.
fn line<T: serde::Serialize>(message: &T) -> String {
    let mut bytes = Vec::new();
    write_line(&mut bytes, message).expect("a write to a vector succeeds");
    String::from_utf8(bytes).expect("the line is UTF-8")
}

#[test]
fn each_request_is_one_json_line() {
    assert_eq!(
        line(&Request::Ask(Ask::blocking(job()))),
        "{\"ask\":{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\"}}\n"
    );
    assert_eq!(
        line(&Request::Ask(Ask::try_only(job()))),
        "{\"ask\":{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\",\"try_only\":true}}\n"
    );
    assert_eq!(line(&Request::Status), "\"status\"\n");
    assert_eq!(
        line(&Request::Done {
            exit_code: Some(3),
            signal: None,
        }),
        "{\"done\":{\"exit_code\":3}}\n"
    );
}

#[test]
fn a_try_ask_and_an_older_blocking_ask_both_round_trip() {
    let older = "{\"ask\":{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\"}}\n";
    assert_eq!(
        read_line::<Request>(&mut BufReader::new(older.as_bytes())).expect("reads"),
        Some(Request::Ask(Ask::blocking(job())))
    );
    let trying = line(&Request::Ask(Ask::try_only(job())));
    assert_eq!(
        read_line::<Request>(&mut BufReader::new(trying.as_bytes())).expect("reads"),
        Some(Request::Ask(Ask::try_only(job())))
    );
    let bad =
        "{\"ask\":{\"label\":\"x\\nforged\",\"pid\":42,\"command\":\"make\",\"try_only\":true}}\n";
    let error = read_line::<Request>(&mut BufReader::new(bad.as_bytes()))
        .expect_err("a newline in a try ask label is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn a_now_request_is_one_json_line_that_reads_back_as_itself() {
    let now = Request::Now {
        job: job(),
        threads: Threads::new(3),
    };
    let text = line(&now);
    assert_eq!(
        text,
        "{\"now\":{\"job\":{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\"},\"jobs\":3}}\n"
    );
    let mut reader = BufReader::new(text.as_bytes());
    assert_eq!(
        read_line::<Request>(&mut reader).expect("the line reads"),
        Some(now)
    );
}

#[test]
fn an_older_seat_request_is_read_as_now() {
    let text = "{\"seat\":{\"job\":{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\",\"lane\":\"fast\"},\"jobs\":3,\"ran_ms\":1500}}\n";
    let mut reader = BufReader::new(text.as_bytes());
    assert_eq!(
        read_line::<Request>(&mut reader).expect("the line reads"),
        Some(Request::Now {
            job: job(),
            threads: Threads::new(3),
        })
    );
    let bad = "{\"seat\":{\"job\":{\"label\":\"x\\nforged\",\"pid\":42,\"command\":\"make\"},\"jobs\":3,\"ran_ms\":1500}}\n";
    let error = read_line::<Request>(&mut BufReader::new(bad.as_bytes()))
        .expect_err("a newline in a seat label is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn each_reply_is_one_json_line() {
    assert_eq!(
        line(&Reply::Granted {
            threads: Threads::new(3)
        }),
        "{\"granted\":{\"jobs\":3}}\n"
    );
    assert_eq!(
        line(&Reply::Queued {
            ahead: 2,
            held: Some(Hold::Full { max_jobs: 1 }),
        }),
        "{\"queued\":{\"ahead\":2,\"held\":{\"hold\":\"full\",\"max_jobs\":1}}}\n"
    );
    let busy = Reply::Busy {
        held: Hold::Full { max_jobs: 1 },
    };
    let busy_text = line(&busy);
    assert_eq!(
        busy_text,
        "{\"busy\":{\"held\":{\"hold\":\"full\",\"max_jobs\":1}}}\n"
    );
    assert_eq!(
        read_line::<Reply>(&mut BufReader::new(busy_text.as_bytes())).expect("reads"),
        Some(busy)
    );
    let jobs = Reply::Jobs(Jobs {
        max_jobs: 1,
        running: vec![job()],
        waiting: Vec::new(),
        held: None,
    });
    assert!(line(&jobs).starts_with("{\"jobs\":{\"max_jobs\":1,\"running\":[{"));
}

#[test]
fn read_line_reads_back_each_line_that_write_line_wrote() {
    let text = line(&Request::Ask(Ask::blocking(job())))
        + &line(&Request::Done {
            exit_code: None,
            signal: None,
        });
    let mut reader = BufReader::new(text.as_bytes());
    assert_eq!(
        read_line::<Request>(&mut reader).expect("the line reads"),
        Some(Request::Ask(Ask::blocking(job())))
    );
    assert_eq!(
        read_line::<Request>(&mut reader).expect("the line reads"),
        Some(Request::Done {
            exit_code: None,
            signal: None,
        })
    );
    assert_eq!(
        read_line::<Request>(&mut reader).expect("the end reads"),
        None
    );
}

#[test]
fn read_line_refuses_a_line_that_is_not_a_message() {
    let mut reader = BufReader::new("{\"fly\":1}\n".as_bytes());
    let error = read_line::<Request>(&mut reader).expect_err("the line is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn a_job_line_whose_label_holds_a_newline_is_refused_as_malformed() {
    let text =
        "{\"ask\":{\"label\":\"x\\nrunning: forged (pid 1)\",\"pid\":42,\"command\":\"make\"}}\n";
    let error = read_line::<Request>(&mut BufReader::new(text.as_bytes()))
        .expect_err("the line is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn a_now_line_whose_label_holds_a_newline_is_refused_as_malformed() {
    let text = "{\"now\":{\"job\":{\"label\":\"x\\nrunning: forged (pid 1)\",\"pid\":42,\"command\":\"make\"},\"jobs\":3}}\n";
    let error = read_line::<Request>(&mut BufReader::new(text.as_bytes()))
        .expect_err("the line is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn an_ask_whose_job_is_an_array_with_a_newline_in_its_label_is_refused_as_malformed() {
    let text = "{\"ask\":[\"x\\nrunning: forged (pid 1)\",42,\"make\"]}\n";
    let error = read_line::<Request>(&mut BufReader::new(text.as_bytes()))
        .expect_err("the line is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn a_jobs_reply_from_an_older_daemon_whose_label_holds_a_newline_lists_the_job_with_a_space() {
    let text = "{\"jobs\":{\"max_jobs\":2,\"running\":[{\"label\":\"a\\nb\",\"pid\":42,\"command\":\"make\"}],\"waiting\":[{\"label\":\"c\\u001b[2J\",\"pid\":43,\"command\":\"make\"}]}}\n";
    let Some(Reply::Jobs(jobs)) =
        read_line::<Reply>(&mut BufReader::new(text.as_bytes())).expect("the line reads")
    else {
        panic!("the line is a jobs reply");
    };
    let labels = |each: &[Job]| {
        each.iter()
            .map(|job| job.label.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&jobs.running), ["a b"]);
    assert_eq!(labels(&jobs.waiting), ["c [2J"]);
}

#[test]
fn a_job_line_whose_label_holds_a_space_and_a_dash_is_read() {
    let text = "{\"ask\":{\"label\":\"api tests - fast\",\"pid\":42,\"command\":\"make\"}}\n";
    let Some(Request::Ask(Ask { job, .. })) =
        read_line::<Request>(&mut BufReader::new(text.as_bytes())).expect("the line reads")
    else {
        panic!("the line is an ask");
    };
    assert_eq!(job.label.as_str(), "api tests - fast");
}

#[test]
fn a_jobs_reply_writes_its_ids_as_json_numbers() {
    let id = Some(JobId::default());
    let jobs = Reply::Jobs(Jobs {
        max_jobs: 2,
        running: vec![Job { id, ..job() }],
        waiting: Vec::new(),
        held: None,
    });
    assert_eq!(
        line(&jobs),
        "{\"jobs\":{\"max_jobs\":2,\"running\":[{\"label\":\"tests\",\"pid\":42,\"command\":\"cargo nextest run\",\"id\":0}],\"waiting\":[],\"held\":null}}\n"
    );
}

#[test]
fn read_line_refuses_a_line_longer_than_the_limit() {
    let long = format!(
        "\"{}\"\n",
        "a".repeat(usize::try_from(MAX_LINE).expect("fits"))
    );
    let mut reader = BufReader::new(long.as_bytes());
    let error = read_line::<Request>(&mut reader).expect_err("the line is refused");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn read_line_accepts_a_line_of_exactly_the_limit() {
    let length = usize::try_from(MAX_LINE).expect("fits");
    // Two quotes and the newline make up the rest of the line.
    let text = "a".repeat(length - 3);
    let line = format!("\"{text}\"\n");
    assert_eq!(line.len(), length);
    let mut reader = BufReader::new(line.as_bytes());
    assert_eq!(
        read_line::<String>(&mut reader).expect("the line reads"),
        Some(text)
    );
}

#[test]
fn a_jobs_reply_from_a_daemon_that_sends_no_hold_reads_as_no_hold() {
    let text = "{\"jobs\":{\"max_jobs\":1,\"running\":[],\"waiting\":[]}}\n";
    let reply = read_line::<Reply>(&mut BufReader::new(text.as_bytes()))
        .expect("the line reads")
        .expect("a reply");
    assert!(
        matches!(reply, Reply::Jobs(Jobs { held: None, .. })),
        "{reply:?}"
    );
}

#[test]
fn a_timeline_request_is_one_json_line() {
    assert_eq!(line(&Request::Timeline), "\"timeline\"\n");
}

#[test]
fn a_done_line_that_carries_a_signal_names_it() {
    assert_eq!(
        line(&Request::Done {
            exit_code: None,
            signal: Some(9),
        }),
        "{\"done\":{\"exit_code\":null,\"signal\":9}}\n"
    );
}

#[test]
fn a_job_with_a_working_directory_carries_it_and_reads_back_as_itself() {
    let asked = Request::Ask(Ask::blocking(Job {
        cwd: Some("/work/repo".to_owned()),
        ..job()
    }));
    let text = line(&asked);
    assert!(text.contains("\"cwd\":\"/work/repo\""), "{text}");
    let read = read_line::<Request>(&mut BufReader::new(text.as_bytes())).expect("reads");
    assert_eq!(read, Some(asked));
}

#[test]
fn a_short_working_directory_is_sent_whole() {
    assert_eq!(job_cwd(Path::new("/work/repo")), "/work/repo");
}

#[test]
fn a_long_working_directory_is_shortened_to_1_kib_on_a_character_boundary() {
    let long = format!("/{}", "é".repeat(MAX_CWD));
    let sent = job_cwd(Path::new(&long));
    assert!(sent.len() <= MAX_CWD, "{}", sent.len());
    assert!(sent.len() >= MAX_CWD - 1, "{}", sent.len());
    assert!(long.starts_with(&sent));
}

/// The request as a daemon that knows no `signal` field reads it.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OlderRequest {
    Done { exit_code: Option<i32> },
}

#[test]
fn an_older_daemon_reads_a_done_line_that_carries_a_signal() {
    let text = line(&Request::Done {
        exit_code: None,
        signal: Some(9),
    });
    let read: Option<OlderRequest> =
        read_line(&mut BufReader::new(text.as_bytes())).expect("the line reads");
    assert_eq!(read, Some(OlderRequest::Done { exit_code: None }));
}

/// A row of every kind that the timeline tests send.
fn timeline() -> Timeline {
    let record = |label: &str, queued, state| JobRecord {
        label: Label::new(label),
        workspace: None,
        short: None,
        queued: Ago::from_millis(queued),
        state,
    };
    Timeline {
        up: Ago::from_millis(9),
        jobs: vec![
            record(
                "a",
                8,
                JobState::Running {
                    started: Ago::from_millis(7),
                },
            ),
            record("b", 6, JobState::Waiting),
            record(
                "c",
                5,
                JobState::Finished {
                    started: Ago::from_millis(4),
                    ended: Ago::from_millis(3),
                    exit: Exit::Signalled { signal: 9 },
                },
            ),
            record(
                "d",
                2,
                JobState::Left {
                    ended: Ago::from_millis(1),
                },
            ),
        ],
        hidden: 0,
        held: Some(Hold::Full { max_jobs: 1 }),
    }
}

#[test]
fn a_timeline_reply_is_one_json_line_that_reads_back() {
    let reply = Reply::Timeline(timeline());
    let text = line(&reply);
    assert_eq!(
        text,
        "{\"timeline\":{\"up\":9,\"jobs\":[\
         {\"label\":\"a\",\"queued\":8,\"state\":{\"running\":{\"started\":7}}},\
         {\"label\":\"b\",\"queued\":6,\"state\":\"waiting\"},\
         {\"label\":\"c\",\"queued\":5,\"state\":{\"finished\":{\"started\":4,\"ended\":3,\"exit\":{\"signalled\":{\"signal\":9}}}}},\
         {\"label\":\"d\",\"queued\":2,\"state\":{\"left\":{\"ended\":1}}}\
         ],\"hidden\":0,\"held\":{\"hold\":\"full\",\"max_jobs\":1}}}\n"
    );
    assert_eq!(
        read_line::<Reply>(&mut BufReader::new(text.as_bytes())).expect("reads"),
        Some(reply)
    );
}

#[test]
fn a_timeline_row_with_a_workspace_and_a_short_command_reads_back() {
    let mut shown = timeline();
    shown.jobs[0].workspace = Some(Label::new("triage"));
    shown.jobs[0].short = Some(Short::new("cargo test"));
    let reply = Reply::Timeline(shown);
    let text = line(&reply);
    assert!(
        text.contains(r#"{"label":"a","workspace":"triage","short":"cargo test","queued""#),
        "{text}"
    );
    assert_eq!(
        read_line::<Reply>(&mut BufReader::new(text.as_bytes())).expect("reads"),
        Some(reply)
    );
}

#[test]
fn a_timeline_that_fits_keeps_every_row() {
    assert_eq!(timeline().fit(), timeline());
}

#[test]
fn the_largest_timeline_reply_leaves_out_its_oldest_rows_until_it_fits_in_one_line() {
    let row = |name: &str| JobRecord {
        // A quote takes two bytes of JSON, so this label is the longest to
        // write.
        label: Label::new(&"\"".repeat(LABEL_BYTES)),
        workspace: Some(Label::new(&"\"".repeat(LABEL_BYTES))),
        short: Some(Short::new(&format!("{name:a<width$}", width = SHORT_BYTES))),
        queued: Ago::from_millis(u64::MAX),
        state: JobState::Finished {
            started: Ago::from_millis(u64::MAX),
            ended: Ago::from_millis(u64::MAX),
            exit: Exit::Signalled { signal: i32::MIN },
        },
    };
    let jobs: Vec<_> = (0..200).map(|n| row(&n.to_string())).collect();
    let fitted = Timeline {
        up: Ago::from_millis(u64::MAX),
        jobs: jobs.clone(),
        hidden: 0,
        held: Some(Hold::Load {
            projected: f64::MAX,
            cores: usize::MAX,
        }),
    }
    .fit();
    assert!(fitted.hidden > 0, "every row fits: {}", fitted.jobs.len());
    assert_eq!(fitted.jobs.len() + fitted.hidden, 200);
    assert_eq!(fitted.jobs[..], jobs[..fitted.jobs.len()]);
    let reply = Reply::Timeline(fitted);
    let length = line(&reply).len();
    assert!(
        u64::try_from(length).expect("fits") <= MAX_LINE,
        "the reply takes {length} bytes"
    );
    assert_eq!(
        read_line::<Reply>(&mut BufReader::new(line(&reply).as_bytes())).expect("reads"),
        Some(reply)
    );
}

#[test]
fn a_label_replaces_each_control_character_with_a_space() {
    assert_eq!(Label::new("a\u{1b}[2Jb\n\u{9b}c").as_str(), "a [2Jb  c");
}

#[test]
fn a_label_without_control_characters_stays_as_it_is() {
    assert_eq!(Label::new("board-cli test").as_str(), "board-cli test");
}

#[test]
fn a_label_that_a_daemon_sends_loses_its_escapes() {
    let label: Label = serde_json::from_str("\"a\\u001b[2J\"").expect("reads");
    assert_eq!(label.as_str(), "a [2J");
}

#[test]
fn a_long_label_is_cut_on_a_character_boundary() {
    let text = format!("{}é", "a".repeat(LABEL_BYTES - 1));
    assert_eq!(Label::new(&text).as_str(), "a".repeat(LABEL_BYTES - 1));
}

#[test]
fn a_label_of_exactly_the_limit_keeps_every_byte() {
    let text = "a".repeat(LABEL_BYTES);
    assert_eq!(Label::new(&text).as_str(), text);
}

#[test]
fn an_exit_code_reports_an_exit_and_a_signal_reports_a_signal() {
    assert_eq!(Exit::reported(Some(2), None), Exit::Exited { code: 2 });
    assert_eq!(Exit::reported(None, Some(9)), Exit::Signalled { signal: 9 });
}

#[test]
fn a_done_with_neither_code_nor_signal_reports_lost() {
    assert_eq!(Exit::reported(None, None), Exit::Lost);
}

#[test]
fn an_age_counts_the_whole_milliseconds_between_two_instants() {
    let start = std::time::Instant::now();
    let later = start + std::time::Duration::from_millis(1500);
    assert_eq!(Ago::between(start, later), Ago::from_millis(1500));
    assert_eq!(Ago::between(later, start), Ago::from_millis(0));
}
