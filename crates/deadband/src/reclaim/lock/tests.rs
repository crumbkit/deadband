use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use super::ReclaimLock;
use crate::daemon::Log;
use crate::history::tests::write_file;
use crate::testing::TestHome;

/// Returns a log that keeps what is written to it, and the buffer it
/// writes to.
fn log() -> (Log, Arc<Mutex<Vec<u8>>>) {
    let written = Arc::new(Mutex::new(Vec::new()));
    (written.clone(), written)
}

/// Returns what `written` holds as text.
fn text(written: &Mutex<Vec<u8>>) -> String {
    String::from_utf8_lossy(&written.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
}

/// Returns the permission bits of `path`.
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .expect("the path reads")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_second_reclaim_finds_the_lock_held_until_the_first_ends() {
    let home = TestHome::new();
    let (log, written) = log();
    let first = ReclaimLock::take(Some(&home), &log).expect("the first reclaim takes the lock");
    assert!(ReclaimLock::take(Some(&home), &log).is_none());
    drop(first);
    assert!(ReclaimLock::take(Some(&home), &log).is_some());
    assert_eq!(text(&written), "", "a held lock is the daemon's to log");
}

#[test]
fn a_reclaim_with_no_state_directory_runs_without_a_lock_and_logs_nothing() {
    let (log, written) = log();
    let lock = ReclaimLock::take(None, &log).expect("the reclaim runs");
    assert!(lock._lock.is_none());
    assert_eq!(text(&written), "");
}

#[test]
fn a_reclaim_whose_lock_file_cannot_be_opened_runs_unlocked_and_logs_why_once() {
    let home = TestHome::new();
    let path = home.join("reclaim.lock");
    std::fs::create_dir(&path).expect("a directory takes the lock file's place");
    let (log, written) = log();
    let lock = ReclaimLock::take(Some(&home), &log).expect("the reclaim runs");
    assert!(lock._lock.is_none(), "the reclaim holds no lock");
    let logged = text(&written);
    assert_eq!(logged.lines().count(), 1, "one line: {logged}");
    assert!(
        logged.contains(&path.display().to_string()),
        "the line names the lock file: {logged}"
    );
    assert!(
        logged.contains("runs without the reclaim lock"),
        "the line says the reclaim runs unlocked: {logged}"
    );
    assert!(
        logged.contains("os error"),
        "the line holds the operating system's error: {logged}"
    );
}

#[test]
fn a_reclaim_whose_lock_file_opens_holds_the_lock_and_logs_nothing() {
    let home = TestHome::new();
    write_file(home.join("reclaim.lock"), "").expect("the lock file is made");
    let (log, written) = log();
    let lock = ReclaimLock::take(Some(&home), &log).expect("the reclaim runs");
    assert!(lock._lock.is_some(), "the reclaim holds the lock");
    assert_eq!(text(&written), "");
}

#[test]
fn a_reclaim_whose_state_directory_cannot_be_made_runs_unlocked_and_logs_why_once() {
    let home = TestHome::new();
    write_file(home.join("state"), "").expect("a file takes the parent's place");
    let directory = home.join("state/deadband");
    let (log, written) = log();
    let lock = ReclaimLock::take(Some(&directory), &log).expect("the reclaim runs");
    assert!(lock._lock.is_none(), "the reclaim holds no lock");
    let logged = text(&written);
    assert_eq!(logged.lines().count(), 1, "one line: {logged}");
    assert!(
        logged.contains(&directory.display().to_string()),
        "the line names the state directory: {logged}"
    );
    assert!(
        logged.contains("runs without the reclaim lock"),
        "the line says the reclaim runs unlocked: {logged}"
    );
    assert!(
        logged.contains("os error"),
        "the line holds the operating system's error: {logged}"
    );
}

#[test]
fn a_reclaim_that_makes_the_state_directory_makes_it_private() {
    let home = TestHome::new();
    let directory = home.join("state/deadband");
    let (log, written) = log();
    let lock = ReclaimLock::take(Some(&directory), &log).expect("the reclaim takes the lock");
    assert!(lock._lock.is_some(), "the lock file is made and held");
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(text(&written), "");
}

#[test]
fn a_reclaim_makes_an_open_state_directory_private() {
    let home = TestHome::new();
    let directory = home.join("deadband");
    std::fs::create_dir(&directory).expect("the directory is made");
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755))
        .expect("the mode changes");
    let (log, _) = log();
    let _lock = ReclaimLock::take(Some(&directory), &log).expect("the reclaim takes the lock");
    assert_eq!(mode(&directory), 0o700);
}
