//! The lock that keeps reclaims to one at a time for a user, whichever
//! daemons are up.

use std::error::Error as _;
use std::path::Path;
use std::time::Instant;

use crumbkit_durable::{LockError, PathLock};

use crate::daemon::{Log, make_state_dir, note};

/// The name of the lock file in the state directory that one reclaim holds.
const LOCK_FILE: &str = "reclaim.lock";

/// The lock that one reclaim holds while it runs. It holds until the value
/// is dropped.
#[derive(Debug)]
pub struct ReclaimLock {
    /// The lock, which holds until it drops, or `None` when the reclaim
    /// runs without one.
    _lock: Option<PathLock>,
}

/// What one try to take the reclaim lock found.
enum Taken {
    /// The reclaim holds the lock.
    Held(PathLock),
    /// Another reclaim holds the lock, so this one does not run now.
    Busy,
    /// The reclaim runs without the lock. `reason` says why the lock could
    /// not be taken, and is `None` when the daemon has no state directory.
    Unlocked { reason: Option<String> },
}

impl ReclaimLock {
    /// Takes the lock in `directory`, which is the state directory, without
    /// waiting, and returns `None` when another reclaim holds it. It makes
    /// the directory with mode 0700 first, or sets that mode on one that
    /// exists. With no directory the reclaim runs without a lock. When the
    /// directory cannot be made, or the lock file cannot be opened or
    /// locked, the reclaim also runs without a lock, and `log` gets one line
    /// that names the path and the error.
    pub fn take(directory: Option<&Path>, log: &Log) -> Option<Self> {
        match try_take(directory) {
            Taken::Held(lock) => Some(Self { _lock: Some(lock) }),
            Taken::Busy => None,
            Taken::Unlocked { reason } => {
                if let Some(reason) = reason {
                    note(
                        log,
                        format_args!(
                            "{reason}, so this reclaim runs without the reclaim lock and another daemon may reclaim at the same time"
                        ),
                    );
                }
                Some(Self { _lock: None })
            }
        }
    }
}

/// Tries the lock in `directory` once, as [`ReclaimLock::take`] describes.
fn try_take(directory: Option<&Path>) -> Taken {
    let Some(directory) = directory else {
        return Taken::Unlocked { reason: None };
    };
    if let Err(error) = make_state_dir(directory) {
        return Taken::Unlocked {
            reason: Some(format!(
                "deadband could not make the state directory {}: {error}",
                directory.display()
            )),
        };
    }
    // A deadline that has passed tries the lock once.
    match PathLock::acquire(&directory.join(LOCK_FILE), Instant::now()) {
        Ok(lock) => Taken::Held(lock),
        Err(LockError::Busy { .. }) => Taken::Busy,
        Err(error) => Taken::Unlocked {
            reason: Some(match error.source() {
                Some(source) => format!("deadband {error}: {source}"),
                None => format!("deadband {error}"),
            }),
        },
    }
}

#[cfg(test)]
mod tests;
