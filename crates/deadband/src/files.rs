//! The owner of reading files and directories (BASE-5). Every other module
//! reads through these functions, and clippy.toml refuses the standard
//! library's reads elsewhere. Writes go through crumbkit-durable's atomic
//! writer, or through crates/deadband/src/history/writer.rs under the DUR-1
//! exception in rust-standards.toml.

use std::fs::{File, ReadDir};
use std::io;
use std::path::Path;

/// Reads the whole file at `path`.
///
/// # Errors
///
/// Returns the error of [`std::fs::read`].
pub(crate) fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/files.rs owns reading files"
    )]
    std::fs::read(path)
}

/// Reads the whole file at `path` as UTF-8 text.
///
/// # Errors
///
/// Returns the error of [`std::fs::read_to_string`].
pub(crate) fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/files.rs owns reading files"
    )]
    std::fs::read_to_string(path)
}

/// Lists the directory at `path`.
///
/// # Errors
///
/// Returns the error of [`std::fs::read_dir`].
pub(crate) fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/files.rs owns reading files"
    )]
    std::fs::read_dir(path)
}

/// Opens the file at `path` for reading.
///
/// # Errors
///
/// Returns the error of [`File::open`].
pub(crate) fn open(path: impl AsRef<Path>) -> io::Result<File> {
    #[expect(
        clippy::disallowed_methods,
        reason = "BASE-5: crates/deadband/src/files.rs owns reading files"
    )]
    File::open(path)
}
