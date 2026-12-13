pub(crate) use crate::facts::{ordinal_cmp, McpServerFacts, SkillFacts};
pub(crate) use crate::publish::{index_skills, inspect_skill, read_zip_files};
use crate::{Error, Result};
use agent_plugins_package::hash::sha256_hex;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub(crate) const GUIDANCE_CHUNK_UTF16_UNITS: usize = 8_000;
pub(crate) const MAX_REFERENCES_RETURNED: usize = 25;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuidanceRead {
    pub text: String,
    pub next_offset: Option<usize>,
    pub references: Vec<String>,
    pub dependencies: Vec<serde_json::Value>,
}

/// Computes the exact SHA-256 fingerprint persisted in `"Endorsements"."Fingerprint"` for an MCP server.
/// Matches .NET `Guidance.Fingerprint(McpServerFacts)` (`JsonSerializer.SerializeToUtf8Bytes(server)` with
/// `JsonSerializerOptions.Default`) byte-for-byte, including PascalCase property order, explicit `null`s,
/// trailing computed `Remote` boolean, and `JavaScriptEncoder.Default` character escaping.
pub(crate) fn mcp_fingerprint(server: &McpServerFacts) -> String {
    let serialized = mcp_fingerprint_json(server);
    sha256_hex(serialized.as_bytes())
}

pub(crate) fn mcp_fingerprint_json(server: &McpServerFacts) -> String {
    let mut out = String::with_capacity(256);
    out.push('{');
    write_stj_field_str(&mut out, "Name", &server.name, true);
    write_stj_field_str(&mut out, "Transport", &server.transport, false);
    write_stj_field_opt_str(&mut out, "Url", server.url.as_deref(), false);
    write_stj_field_opt_str(&mut out, "Command", server.command.as_deref(), false);
    write_stj_field_str_array(&mut out, "Args", &server.args, false);
    write_stj_field_opt_str(&mut out, "Auth", server.auth.as_deref(), false);
    write_stj_field_opt_str(&mut out, "Runtime", server.runtime.as_deref(), false);
    write_stj_field_str_array(&mut out, "HeaderNames", &server.header_names, false);
    out.push_str(",\"Env\":[");
    for (idx, var) in server.env.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push('{');
        write_stj_field_str(&mut out, "Name", &var.name, true);
        write_stj_field_bool(&mut out, "Required", var.required, false);
        write_stj_field_bool(&mut out, "Secret", var.secret, false);
        write_stj_field_opt_str(&mut out, "Description", var.description.as_deref(), false);
        write_stj_field_opt_str(&mut out, "HelpUrl", var.help_url.as_deref(), false);
        out.push('}');
    }
    out.push(']');
    write_stj_field_opt_str(&mut out, "Path", server.path.as_deref(), false);
    write_stj_field_bool(&mut out, "Remote", server.is_remote(), false);
    out.push('}');
    out
}

fn write_stj_field_str(out: &mut String, name: &str, value: &str, first: bool) {
    if !first {
        out.push(',');
    }
    out.push('"');
    out.push_str(name);
    out.push_str("\":");
    write_stj_string(out, value);
}

fn write_stj_field_opt_str(out: &mut String, name: &str, value: Option<&str>, first: bool) {
    if !first {
        out.push(',');
    }
    out.push('"');
    out.push_str(name);
    out.push_str("\":");
    match value {
        Some(text) => write_stj_string(out, text),
        None => out.push_str("null"),
    }
}

fn write_stj_field_bool(out: &mut String, name: &str, value: bool, first: bool) {
    if !first {
        out.push(',');
    }
    out.push('"');
    out.push_str(name);
    out.push_str("\":");
    out.push_str(if value { "true" } else { "false" });
}

fn write_stj_field_str_array(out: &mut String, name: &str, items: &[String], first: bool) {
    if !first {
        out.push(',');
    }
    out.push('"');
    out.push_str(name);
    out.push_str("\":[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_stj_string(out, item);
    }
    out.push(']');
}

/// Escapes a string identically to .NET `System.Text.Json` with `JavaScriptEncoder.Default`.
fn write_stj_string(out: &mut String, value: &str) {
    out.push('"');
    let mut utf16 = [0u16; 2];
    for ch in value.chars() {
        match ch {
            '\u{0008}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{000C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20
                || matches!(c, '"' | '&' | '\'' | '+' | '<' | '>' | '`')
                || (c as u32) >= 0x7F =>
            {
                for unit in c.encode_utf16(&mut utf16) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Verifies archive digest and recomputes the skill's fingerprint against every file under its folder.
pub(crate) fn verified_files(
    skill: &SkillFacts,
    archive: &[u8],
    digest: &str,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if skill.fingerprint.is_none() || !sha256_hex(archive).eq_ignore_ascii_case(digest) {
        return Err(Error::conflict(
            "The selected archive could not be verified.",
        ));
    }

    let files = read_zip_files(archive)?;
    if inspect_skill(skill, &files).fingerprint != skill.fingerprint {
        return Err(Error::conflict(
            "The selected skill changed. Discover it again.",
        ));
    }
    Ok(files)
}

/// Reads `SKILL.md` or a listed `references/*` file with an 8,000 UTF-16 code-unit window,
/// rejecting low-surrogate offsets and never splitting a UTF-16 surrogate pair across pages.
pub(crate) fn read_guidance(
    skill: &SkillFacts,
    archive: &[u8],
    digest: &str,
    reference: Option<&str>,
    offset: i32,
    dependencies: Vec<serde_json::Value>,
) -> Result<GuidanceRead> {
    let files = verified_files(skill, archive, digest)?;
    let root = skill
        .path
        .as_deref()
        .ok_or_else(|| Error::conflict("The selected skill changed. Discover it again."))?;
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let refs_prefix = format!("{prefix}references/");

    let mut references: Vec<String> = files
        .keys()
        .filter(|path| path.starts_with(&refs_prefix))
        .map(|path| path[prefix.len()..].to_string())
        .collect();
    references.sort_by(|a, b| ordinal_cmp(a, b));

    if let Some(wanted) = reference {
        if !references.iter().any(|item| item == wanted) {
            return Err(Error::not_found("The reference"));
        }
    }

    let target = format!("{prefix}{}", reference.unwrap_or("SKILL.md"));
    let bytes = files
        .get(&target)
        .ok_or_else(|| Error::conflict("The selected skill changed. Discover it again."))?;
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Error::conflict("The selected skill changed. Discover it again."))?;

    let (chunk, next_offset) = slice_utf16_page(text, offset)?;
    references.truncate(MAX_REFERENCES_RETURNED);

    Ok(GuidanceRead {
        text: chunk,
        next_offset,
        references,
        dependencies,
    })
}

/// Slices `text` at a UTF-16 code-unit `offset`, taking at most 8,000 UTF-16 code units without
/// splitting a surrogate pair. Matches `Guidance.Read` lines 92-105.
pub(crate) fn slice_utf16_page(text: &str, offset: i32) -> Result<(String, Option<usize>)> {
    if offset < 0 {
        return Err(Error::invalid(
            "Use the nextOffset returned by the previous read.",
        ));
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = offset as usize;
    if start > units.len() || (start < units.len() && is_low_surrogate(units[start])) {
        return Err(Error::invalid(
            "Use the nextOffset returned by the previous read.",
        ));
    }

    let mut end = start
        .saturating_add(GUIDANCE_CHUNK_UTF16_UNITS)
        .min(units.len());
    if end < units.len() && is_low_surrogate(units[end]) {
        end -= 1;
    }

    let chunk = String::from_utf16(&units[start..end])
        .map_err(|_| Error::internal("Failed to decode UTF-16 guidance slice."))?;
    let next_offset = if end < units.len() { Some(end) } else { None };
    Ok((chunk, next_offset))
}

fn is_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}
