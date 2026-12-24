//! The text of a CSV export. It has no setting and does not depend on a language.

use chrono::{FixedOffset, Local, TimeZone as _};

/// One Series of an export: a column of the file, or three with the minimum and the maximum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub sensor: String,
    pub name: String,
    /// The unit as the screens show it: "°C".
    pub unit: String,
}

/// A field, in double quotes when it holds a comma, a double quote or a line break.
pub fn field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// The header row, without its line end.
pub fn header(columns: &[Column], min_max: bool) -> String {
    let mut row = "time".to_owned();
    for column in columns {
        let same = columns
            .iter()
            .filter(|other| other.name == column.name && other.unit == column.unit)
            .count();
        let name = if same > 1 {
            format!("{} [{}]", column.name, column.sensor)
        } else {
            column.name.clone()
        };
        let kinds: &[&str] = if min_max {
            &["", " min", " max"]
        } else {
            &[""]
        };
        for kind in kinds {
            let text = if column.unit.is_empty() {
                format!("{name}{kind}")
            } else {
                format!("{name}{kind} ({})", column.unit)
            };
            row.push(',');
            row.push_str(&field(&text));
        }
    }
    row
}

/// A number with a decimal point, 3 decimals at most and no trailing zero.
pub fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

/// A Unix time in the form of `pattern`, in the local time that `offset` gives: the seconds east
/// of UTC at a Unix time.
pub(super) fn local(t: i64, offset: &dyn Fn(i64) -> i32, pattern: &str) -> String {
    FixedOffset::east_opt(offset(t))
        .and_then(|zone| zone.timestamp_opt(t, 0).single())
        .map_or_else(String::new, |time| time.format(pattern).to_string())
}

/// The seconds that the time zone of the system is east of UTC at a Unix time.
pub fn system_offset(t: i64) -> i32 {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or(0, |time| time.offset().local_minus_utc())
}

/// "2026-11-25T17:13:05+01:00".
pub fn time(t: i64, offset: &dyn Fn(i64) -> i32) -> String {
    local(t, offset, "%Y-%m-%dT%H:%M:%S%:z")
}
