//! Reads the config file's TOML text into its serde type, and writes an age
//! as the daemon's log and status print it.

use std::fmt;
use std::time::Duration;

use jiff::fmt::friendly::SpanPrinter;
use serde::de::DeserializeOwned;

/// Reads `text` as TOML into a `T`.
///
/// # Errors
///
/// Returns, in one line, the toml crate's message and the line and column
/// where the error starts, counted from 1, as crumbkit's `toml_problem`
/// writes them. toml's own display spreads over several lines with a
/// snippet of the file, and the daemon logs a refusal in one line.
pub(super) fn from_toml<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    toml::from_str(text)
        .map_err(|error: toml::de::Error| crumbkit::toml_problem(text, &error).to_string())
}

/// The length of a day in an age, which is always 24 hours.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// An age as the daemon's log and `deadband status` print it, in its largest
/// units first, such as "1m", "50m", "1h 30m" or "1day 2h".
pub(crate) struct ShownAge(pub(crate) Duration);

impl fmt::Display for ShownAge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.as_secs() / DAY.as_secs();
        let rest = Duration::new(self.0.as_secs() % DAY.as_secs(), self.0.subsec_nanos());
        let printer = SpanPrinter::new();
        match days {
            0 => f.write_str(&printer.unsigned_duration_to_string(&rest)),
            _ => {
                let unit = if days == 1 { "day" } else { "days" };
                write!(f, "{days}{unit}")?;
                if rest.is_zero() {
                    return Ok(());
                }
                write!(f, " {}", printer.unsigned_duration_to_string(&rest))
            }
        }
    }
}
