//! The owner of every `std::sync` lock in deadband (BASE-50), so the
//! decision about poisoning has one home. clippy.toml refuses the lock, wait
//! and poison-recovery methods of `std::sync` everywhere else.
//!
//! deadband has five locks, and each recovers a poisoned lock with
//! `PoisonError::into_inner`, because none can be left half-changed. The
//! release profile also sets `panic = "abort"`, so in a release build a
//! panic ends the process before another thread can take the lock.
//!
//! - The daemon's state (`Shared` in crates/deadband/src/daemon.rs). Every
//!   change to it is one call on the state.
//! - The daemon's log (`Log` in crates/deadband/src/daemon.rs). Each write
//!   is one line, and a line that a panic cut short loses only that line.
//! - The count of running `on_stuck` commands (`Running` in
//!   crates/deadband/src/daemon/watch/hook.rs). Each change to it is one
//!   increment or decrement.
//! - Whether a job still runs (`live` in crates/deadband/src/job/forward.rs),
//!   which `deadband run` sets once, from true to false.
//! - A lease's seat (`Seat` in crates/deadband/src/client/lease.rs). Every
//!   change to it is one assignment, and the job's thread must keep going.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Locks `mutex`, waiting while another thread holds it. A poisoned lock is
/// recovered, because every lock in deadband guards data that each change
/// leaves whole, as the module's documentation says for each lock.
pub(crate) fn take<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-50: crates/deadband/src/lock.rs takes every std::sync lock and recovers a poisoned one"
    )]
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on `changed` with `guard` for at most `timeout`, while `waiting`
/// holds for the guarded data, and returns the guard. A poisoned lock is
/// recovered, as [`take`] says.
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
