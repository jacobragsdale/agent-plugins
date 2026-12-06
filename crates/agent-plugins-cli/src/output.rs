//! What a command prints: with `--json`, exactly one envelope on stdout
//! (`{"ok":true,"data":…}` or `{"ok":false,"error":{…}}`); without it, words
//! for a person on stdout and failures on stderr.

use crate::error::CliError;
use serde::Serialize;
use serde_json::{json, Value};
use std::fmt::Write as _;

/// A finished command: its data for `--json`, and the same in words.
pub struct Report {
    pub data: Value,
    pub text: String,
}

impl Report {
    pub fn new(data: impl Serialize, text: impl Into<String>) -> Result<Self, CliError> {
        Ok(Self {
            data: serde_json::to_value(data).map_err(|error| {
                CliError::internal(format!("Could not encode the result: {error}"))
            })?,
            text: text.into(),
        })
    }
}

/// Lines of human output, built up as a command runs.
#[derive(Default)]
pub struct Text(String);

impl Text {
    pub fn line(&mut self, line: impl AsRef<str>) -> &mut Self {
        let _ = writeln!(self.0, "{}", line.as_ref());
        self
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

pub fn success_envelope(data: &Value) -> Value {
    json!({ "ok": true, "data": data })
}

pub fn error_envelope(error: &CliError) -> Value {
    json!({ "ok": false, "error": error.to_json() })
}

/// Prints the result and returns the exit status.
pub fn finish(result: Result<Report, CliError>, json: bool) -> i32 {
    match result {
        Ok(report) => {
            if json {
                print_json(&success_envelope(&report.data));
            } else if !report.text.is_empty() {
                emit(&report.text);
            }
            0
        }
        Err(error) => {
            if json {
                print_json(&error_envelope(&error));
            } else {
                let problem = error.problem();
                eprintln!("error: {}", problem.message);
                if let Some(hint) = &problem.hint {
                    eprintln!("hint: {hint}");
                }
            }
            error.exit_code()
        }
    }
}

fn print_json(value: &Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => emit(&format!("{text}\n")),
        Err(error) => eprintln!("error: could not encode the result: {error}"),
    }
}

/// Writes to stdout. A reader that went away (`| head`) is not worth a
/// panic: the exit status still says how the command went.
pub fn emit(text: &str) {
    use std::io::Write as _;
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

/// `value` cut to `max` characters with an ellipsis.
pub fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_string()
    } else {
        format!(
            "{}…",
            value
                .chars()
                .take(max.saturating_sub(1))
                .collect::<String>()
        )
    }
}

/// `none` for an empty list, else the items joined with commas.
pub fn listed(values: &[String]) -> String {
    if values.is_empty() {
        "none".to_string()
    } else {
        values.join(", ")
    }
}

/// A JSON value as words: strings bare, `null` as `-`.
pub fn plain(value: &Value) -> String {
    match value {
        Value::Null => "-".to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelopes_have_the_documented_shape() {
        assert_eq!(
            success_envelope(&json!({ "id": "acme/tools" })),
            json!({ "ok": true, "data": { "id": "acme/tools" } })
        );
        let error = CliError::not_found("acme/tools is not installed.")
            .with_hint("Run `agent-plugins list`.");
        assert_eq!(
            error_envelope(&error),
            json!({
                "ok": false,
                "error": {
                    "code": "not_found",
                    "message": "acme/tools is not installed.",
                    "hint": "Run `agent-plugins list`.",
                    "details": null,
                },
            })
        );
    }

    #[test]
    fn long_values_are_cut_with_an_ellipsis() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(listed(&[]), "none");
        assert_eq!(plain(&Value::Null), "-");
    }
}
