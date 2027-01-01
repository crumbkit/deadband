//! The owner of reading files (BASE-5). Every other module reads through
//! this function, and clippy.toml refuses the standard library's reads
//! elsewhere.

#[cfg(any(target_os = "linux", target_os = "android"))]
use std::io;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::path::Path;

/// Reads the whole file at `path` as UTF-8 text.
///
/// # Errors
///
/// Returns the error of [`std::fs::read_to_string`].
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/files.rs owns reading files"
    )]
    std::fs::read_to_string(path)
}
