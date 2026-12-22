//! The owner of every `std::sync` lock in deadband (BASE-50), so the
//! decision about poisoning has one home. clippy.toml refuses the lock, wait
//! and poison-recovery methods of `std::sync` everywhere else.
//!
//! deadband has five locks. The daemon's state refuses a poisoned lock with
//! [`Poisoned`], through [`take_whole`]:
//!
//! - The daemon's state (`Shared` in crates/deadband/src/daemon.rs). A
//!   thread changes it in several steps under one guard, such as queueing a
//!   job and then granting the jobs that may start, so a panic between two
//!   steps can leave a job counted as running whose client never hears of
//!   its grant. A thread that finds the lock poisoned stops, and the
//!   daemon's sampler and watchdog then stop the daemon, so launchd starts
//!   a new one and each client starts its job at once. The release
//!   profile's `panic = "abort"` ends the process at the panic, so only
//!   debug and test builds reach this.
//!
//! The other four recover a poisoned lock with `PoisonError::into_inner`,
//! through [`take`], because each change to their data is one step, so a
//! panic cannot leave it half-changed:
//!
//! - The daemon's log (`Log` in crates/deadband/src/daemon.rs). Each write
//!   is one line, and a line that a panic cut short loses only that line.
//! - The count of running `on_stuck` commands (`Running` in
//!   crates/deadband/src/daemon/watch/hook.rs). Each change to it is one
//!   increment or decrement.
//! - Whether a job still runs (`live` in crates/deadband/src/job/forward.rs),
//!   which `deadband run` sets once, from true to false.
//! - A lease's seat (`Seat` in crates/deadband/src/client/lease.rs). Every
//!   change to it is one assignment, and the job's thread must keep going.

use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A lock that a thread panicked while it held, so its data may be
/// half-changed and no thread may use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Poisoned;

impl fmt::Display for Poisoned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a thread panicked while it held the lock and may have left its data half-changed",
        )
    }
}

impl std::error::Error for Poisoned {}

/// Locks `mutex`, waiting while another thread holds it, and returns
/// [`Poisoned`] when a thread panicked while it held the lock. Only the
/// daemon's state takes its lock this way, as the module's documentation
/// says.
pub(crate) fn take_whole<T: ?Sized>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, Poisoned> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs takes every std::sync lock and refuses a poisoned state lock"
    )]
    mutex.lock().map_err(|_| Poisoned)
}

/// Locks `mutex`, waiting while another thread holds it. A poisoned lock is
/// recovered, because each change to the data of the four locks that take
/// it this way is one step, as the module's documentation says for each.
pub(crate) fn take<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs takes every std::sync lock and recovers a poisoned one"
    )]
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on `changed` with `guard` for at most `timeout`, while `waiting`
/// holds for the guarded data, and returns the guard. A poisoned lock is
/// recovered, as [`take`] says. Only locks that [`take`] takes wait here.
pub(crate) fn wait_timeout_while<'a, T>(
    changed: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
    waiting: impl FnMut(&mut T) -> bool,
) -> MutexGuard<'a, T> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs waits on every std::sync lock and recovers a poisoned one"
    )]
    changed
        .wait_timeout_while(guard, timeout, waiting)
        .map_or_else(|poisoned| poisoned.into_inner().0, |(guard, _)| guard)
}

/// Waits on `changed` with `guard` until another thread notifies it, and
/// returns the guard. A poisoned lock is recovered, as [`take`] says. Only
/// the tests wait without a timeout.
#[cfg(test)]
pub(crate) fn wait<'a, T>(changed: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs waits on every std::sync lock and recovers a poisoned one"
    )]
    changed.wait(guard).unwrap_or_else(PoisonError::into_inner)
}

/// Reports whether `mutex` cannot be taken now without waiting, because
/// another thread holds it or it is poisoned. Only the tests ask.
#[cfg(test)]
pub(crate) fn is_held<T: ?Sized>(mutex: &Mutex<T>) -> bool {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs takes every std::sync lock"
    )]
    let tried = mutex.try_lock();
    tried.is_err()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::thread;

    use super::{Poisoned, take, take_whole};

    /// Returns a lock that a thread panicked while it held.
    fn poisoned() -> Arc<Mutex<u32>> {
        let mutex = Arc::new(Mutex::new(1));
        let held = Arc::clone(&mutex);
        let panicked = thread::spawn(move || {
            let _guard = take(&held);
            panic!("the test panics while it holds the lock");
        })
        .join();
        assert!(panicked.is_err(), "the test thread panicked");
        mutex
    }

    #[test]
    fn take_whole_refuses_a_poisoned_lock() {
        assert_eq!(take_whole(&poisoned()).err(), Some(Poisoned));
    }

    #[test]
    fn take_whole_takes_a_lock_that_no_panic_poisoned() {
        let mutex = Mutex::new(1);
        assert_eq!(take_whole(&mutex).map(|guard| *guard), Ok(1));
    }

    #[test]
    fn take_recovers_a_poisoned_lock() {
        assert_eq!(*take(&poisoned()), 1);
    }
}
