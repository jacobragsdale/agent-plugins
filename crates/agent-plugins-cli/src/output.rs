//! What a command prints: with `--json`, exactly one envelope on stdout
//! (`{"ok":true,"data":…}` or `{"ok":false,"error":{…}}`); without it, words
//! for a person on stdout and failures on stderr.

use crate::error::CliError;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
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

/// Projects `data` down to the requested dot-separated paths (for example
/// `valid,packages.packageId,packages.valid`).
///
/// Unknown or misspelled field names produce human-readable warnings listing
/// valid keys at that object level, never cutting JSON mid-document.
pub fn project_fields(data: &Value, fields: &[String]) -> (Value, Vec<String>) {
    let paths: Vec<Vec<&str>> = fields
        .iter()
        .map(|raw| {
            raw.split('.')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|segs| !segs.is_empty())
        .collect();
    if paths.is_empty() {
        return (data.clone(), Vec::new());
    }
    let mut warnings = BTreeSet::new();
    let projected = project_value(data, &paths, "", &mut warnings);
    (projected, warnings.into_iter().collect())
}

fn project_value(
    value: &Value,
    paths: &[Vec<&str>],
    prefix: &str,
    warnings: &mut BTreeSet<String>,
) -> Value {
    match value {
        Value::Object(map) => {
            let mut grouped: Vec<(&str, Vec<Vec<&str>>)> = Vec::new();
            for path in paths {
                let head = path[0];
                let rest = path[1..].to_vec();
                if let Some((_, list)) = grouped.iter_mut().find(|(k, _)| *k == head) {
                    list.push(rest);
                } else {
                    grouped.push((head, vec![rest]));
                }
            }

            let mut out = Map::new();
            let valid_keys: Vec<&str> = map.keys().map(String::as_str).collect();
            for (head, tails) in grouped {
                let full_name = if prefix.is_empty() {
                    head.to_string()
                } else {
                    format!("{prefix}.{head}")
                };
                let Some(child) = map.get(head) else {
                    let valid = if valid_keys.is_empty() {
                        "none".to_string()
                    } else {
                        valid_keys.join(", ")
                    };
                    warnings.insert(format!(
                        "warning: unknown field `{full_name}` (valid fields here: {valid})"
                    ));
                    continue;
                };
                let wants_whole = tails.iter().any(|t| t.is_empty());
                if wants_whole {
                    out.insert(head.to_string(), child.clone());
                } else {
                    let nested: Vec<Vec<&str>> =
                        tails.into_iter().filter(|t| !t.is_empty()).collect();
                    out.insert(
                        head.to_string(),
                        project_value(child, &nested, &full_name, warnings),
                    );
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| project_value(item, paths, prefix, warnings))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Prints the result and returns the exit status.
pub fn finish(result: Result<Report, CliError>, json: bool, fields: &[String]) -> i32 {
    match result {
        Ok(report) => {
            if json {
                let (data, warnings) = if fields.is_empty() {
                    (report.data, Vec::new())
                } else {
                    project_fields(&report.data, fields)
                };
                for warning in warnings {
                    eprintln!("{warning}");
                }
                print_json(&success_envelope(&data));
            } else {
                if !fields.is_empty() {
                    eprintln!("warning: --fields only applies with --json.");
                }
                if !report.text.is_empty() {
                    emit(&report.text);
                }
            }
            0
        }
        Err(error) => {
            // Never strip or hide error details (such as pending approvals or
            // validation failures) even when --fields is set.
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
            success_envelope(&json!({ "id": "contoso/tools" })),
            json!({ "ok": true, "data": { "id": "contoso/tools" } })
        );
        let error = CliError::not_found("contoso/tools is not installed.")
            .with_hint("Run `agent-plugins list`.");
        assert_eq!(
            error_envelope(&error),
            json!({
                "ok": false,
                "error": {
                    "code": "not_found",
                    "message": "contoso/tools is not installed.",
                    "hint": "Run `agent-plugins list`.",
                    "details": null,
                },
            })
        );
    }

    #[test]
    fn nested_field_projection_selects_paths_and_warns_on_unknown_fields() {
        let data = json!({
            "valid": true,
            "namespace": "ops",
            "packages": [
                { "packageId": "a", "valid": true, "fileCount": 2 },
                { "packageId": "b", "valid": false, "fileCount": 3 }
            ]
        });
        let fields = vec![
            "valid".to_string(),
            "packages.packageId".to_string(),
            "packages.valid".to_string(),
            "bogus".to_string(),
            "packages.missing".to_string(),
        ];
        let (projected, warnings) = project_fields(&data, &fields);
        assert_eq!(
            projected,
            json!({
                "valid": true,
                "packages": [
                    { "packageId": "a", "valid": true },
                    { "packageId": "b", "valid": false }
                ]
            })
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings
            .iter()
            .any(|w| w.contains("`bogus`") && w.contains("namespace")));
        assert!(warnings
            .iter()
            .any(|w| w.contains("`packages.missing`") && w.contains("fileCount")));
    }

    #[test]
    fn long_values_are_cut_with_an_ellipsis() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(listed(&[]), "none");
        assert_eq!(plain(&Value::Null), "-");
    }
}
