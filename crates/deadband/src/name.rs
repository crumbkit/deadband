//! How `deadband status` and `deadband top` name a job from its workspace,
//! its label and its short command, and how the daemon finds a job's
//! workspace from `.deadband-workspace` and its short command from its
//! command line.
//!
//! The workspace and the label are separate fields. A display joins them
//! with a middle dot, and leaves the label out when it adds nothing: when it
//! equals the workspace, as for `mxv up`, whose label is the workspace name,
//! or when it equals the first word of the short command, which is the label
//! that `deadband run` gives when `--label` is absent. A job with no short
//! command, as from an older daemon, always shows its label.

use std::fs;
use std::path::Path;

use crate::protocol::{Label, Short};

#[cfg(test)]
mod tests;

/// The name of the file that marks a workspace directory. A tool that makes
/// workspaces, such as mxv, writes it, and the workspace is the name of the
/// directory that holds it.
pub const WORKSPACE_MARKER: &str = ".deadband-workspace";

/// The most directories that the walk up from a job's working directory
/// visits, the working directory included. A marker above them is not found,
/// and the job has no workspace.
const MAX_DEPTH: usize = 64;

/// The most bytes in a short command's program name. A longer word is left
/// out, because a long word is more likely to be a token.
const MAX_WORD: usize = 32;

/// The program whose leading `NAME=value` words set the environment of the
/// program that follows them.
const ENV: &str = "env";

/// Walks up from `cwd` to the first directory that holds
/// [`WORKSPACE_MARKER`] as a regular file, visiting at most 64 directories,
/// and returns that directory's name. A relative path or a path with no
/// marker gives `None`.
#[must_use]
pub fn workspace_of(cwd: &Path) -> Option<Label> {
    if !cwd.is_absolute() {
        return None;
    }
    for directory in cwd.ancestors().take(MAX_DEPTH) {
        if fs::symlink_metadata(directory.join(WORKSPACE_MARKER))
            .is_ok_and(|metadata| metadata.is_file())
        {
            return directory
                .file_name()
                .map(|name| Label::new(&name.to_string_lossy()));
        }
    }
    None
}

/// Returns the short command of `command`: the program's file name when it
/// is plain, or an empty string otherwise. A leading `env` and the
/// `NAME=value` words after it are skipped, so the program is the word that
/// follows them. Arguments never reach the result, because a command line
/// can hold a secret.
#[must_use]
pub fn short_command(command: &str) -> String {
    let mut words = command.split_whitespace().peekable();
    if words.peek().map(|word| file_name(word)) == Some(ENV) {
        words.next();
        while words.next_if(|word| word.contains('=')).is_some() {}
    }
    words
        .next()
        .map(file_name)
        .filter(|name| plain_program(name))
        .unwrap_or_default()
        .to_owned()
}

/// Returns the file name of the program word `word`, the part after its last
/// `/`.
fn file_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Reports whether `word` is a plain program name: it starts with a
/// lowercase ASCII letter, holds only lowercase ASCII letters, digits, `.`,
/// `-` and `_`, and has at most [`MAX_WORD`] bytes.
fn plain_program(word: &str) -> bool {
    word.len() <= MAX_WORD
        && word.starts_with(|first: char| first.is_ascii_lowercase())
        && word.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || byte == b'.'
                || byte == b'-'
                || byte == b'_'
        })
}

/// Reports whether the job column of `deadband top` shows the label of a
/// job in `workspace`, labelled `label`, whose short command is `short`.
#[must_use]
pub fn shows_label(workspace: Option<&str>, label: &str, short: Option<&str>) -> bool {
    let Some(short) = short.filter(|short| !short.is_empty()) else {
        return true;
    };
    workspace != Some(label) && short.split(' ').next() != Some(label)
}

/// Returns the name that `deadband status` gives a job: the workspace and
/// the label joined by a middle dot, or the one of them that shows. A job
/// with no workspace is named by its label.
#[must_use]
pub fn name(workspace: Option<&Label>, label: &Label, short: Option<&Short>) -> String {
    let workspace = workspace.map(Label::as_str);
    let label = label.as_str();
    let short = short.map(Short::as_str);
    match workspace {
        Some(workspace) if workspace != label && shows_label(Some(workspace), label, short) => {
            format!("{workspace} · {label}")
        }
        Some(workspace) => workspace.to_owned(),
        None => label.to_owned(),
    }
}
