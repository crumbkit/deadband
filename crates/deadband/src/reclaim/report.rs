//! Reads what a reclaimer printed: the bytes it freed, the items it kept
//! and the items it could not reclaim.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::one_line;
use crate::protocol::{Label, Short};

/// The most failed items that a [`Failures`] lists, so that the daemon's
/// answer to `deadband status` fits in one line of the socket protocol
/// however many items fail.
const LISTED: usize = 8;

/// The most failed items that a line of text names.
const NAMED: usize = 3;

/// What a reclaimer printed with `--json`: the bytes it freed, or would
/// free on a dry run, and the items that free any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The sum of each item's `freed`.
    pub freed_bytes: u64,
    /// The `name` of each item whose `freed` is above 0.
    pub items: Vec<String>,
    /// Each item whose `state` is `kept`, with its `reason`.
    pub kept: Vec<Kept>,
    /// The items that the reclaimer could not reclaim.
    pub failures: Failures,
}

/// An item that a reclaimer leaves as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The item's `name`, or empty when it has none.
    pub name: String,
    /// The item's `reason`, or empty when it gives none.
    pub why: String,
}

/// The fields of a reclaimer's JSON that deadband reads. It ignores every
/// other field.
#[derive(Deserialize)]
struct Printed {
    /// The items the reclaimer considered.
    data: Vec<Item>,
    /// The items the reclaimer could not reclaim. Any JSON reads, because a
    /// reclaimer that means something else by the name still gives a
    /// report.
    #[serde(default)]
    failures: Value,
}

/// One item of a reclaimer's `data`.
#[derive(Deserialize)]
struct Item {
    /// The item's name, for the log.
    #[serde(default)]
    name: Option<String>,
    /// The bytes the item freed, or would free on a dry run.
    freed: u64,
    /// What the reclaimer did or would do with the item, such as `kept`.
    #[serde(default)]
    state: Option<String>,
    /// Why the reclaimer did that, for a kept item.
    #[serde(default)]
    reason: Option<String>,
}

impl Report {
    /// Reads a reclaimer's standard output: one JSON object whose `data`
    /// is an array of objects, each with a `freed` number of bytes and an
    /// optional `name`. It may hold `failures`, an array of objects, each
    /// with a `code` and an optional `key`; an entry without a `code` is
    /// ignored.
    ///
    /// # Errors
    ///
    /// Returns, in one line, why the output is not such an object.
    pub fn parse(stdout: &[u8]) -> Result<Self, String> {
        let printed: Printed = serde_json::from_slice(stdout).map_err(|error| one_line(&error))?;
        let freed_bytes = printed
            .data
            .iter()
            .fold(0_u64, |sum, item| sum.saturating_add(item.freed));
        let kept = printed
            .data
            .iter()
            .filter(|item| item.state.as_deref() == Some("kept"))
            .map(|item| Kept {
                name: item.name.clone().unwrap_or_default(),
                why: item.reason.clone().unwrap_or_default(),
            })
            .collect();
        let items = printed
            .data
            .into_iter()
            .filter(|item| item.freed > 0)
            .filter_map(|item| item.name)
            .collect();
        Ok(Self {
            freed_bytes,
            items,
            kept,
            failures: Failures::read(&printed.failures),
        })
    }
}

/// An item that a reclaimer could not reclaim. deadband cuts `key` to 64
/// bytes and `code` to 98 bytes. It replaces each control character in
/// either value with a space, so a reclaimer's output cannot add a line to
/// the daemon's log or put a terminal escape sequence in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FailedItem {
    /// The item's name, or `null` when the reclaimer gave none.
    pub key: Option<Label>,
    /// The code of the failure, such as `mxv::workspace::busy`.
    pub code: Short,
}

impl FailedItem {
    /// Reads one entry of a reclaimer's `failures`, or returns `None` when
    /// it holds no `code`.
    fn read(entry: &Value) -> Option<Self> {
        let text = |name: &str| entry.get(name).and_then(Value::as_str);
        let code = Short::new(text("code")?);
        if code.as_str().trim().is_empty() {
            return None;
        }
        let key = text("key")
            .map(Label::new)
            .filter(|key| !key.as_str().trim().is_empty());
        Some(Self { key, code })
    }
}

impl fmt::Display for FailedItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "{} ({})", key.as_str(), self.code.as_str()),
            None => f.write_str(self.code.as_str()),
        }
    }
}

/// The items that a reclaimer could not reclaim while it reclaimed the
/// others. It prints as one line that names at most three of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Failures {
    /// The items that the reclaimer could not reclaim, at most the first 8,
    /// each with the code of its failure. An older daemon sends none.
    #[serde(default, rename = "failures")]
    pub listed: Vec<FailedItem>,
    /// How many items failed beyond those that `failures` lists.
    #[serde(default, rename = "failures_more")]
    pub more: usize,
}

impl Failures {
    /// Reads a reclaimer's `failures`. Anything other than an array of
    /// objects with a `code` gives no failed item.
    fn read(printed: &Value) -> Self {
        let entries = printed.as_array().map_or(&[][..], Vec::as_slice);
        let mut failed = entries.iter().filter_map(FailedItem::read);
        Self {
            listed: failed.by_ref().take(LISTED).collect(),
            more: failed.count(),
        }
    }

    /// Reports whether no item failed.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.listed.is_empty() && self.more == 0
    }
}

impl fmt::Display for Failures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.listed.len().saturating_add(self.more);
        let items = if count == 1 { "item" } else { "items" };
        write!(f, "{count} {items} failed: ")?;
        for (place, item) in self.listed.iter().take(NAMED).enumerate() {
            let before = if place == 0 { "" } else { ", " };
            write!(f, "{before}{item}")?;
        }
        match count.saturating_sub(NAMED) {
            0 => Ok(()),
            rest => write!(f, " and {rest} more"),
        }
    }
}
