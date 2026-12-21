//! Portable MCP configuration parser and validator.
//!
//! The document keeps the shape of the Agent Plugins 1.0.0 `mcp.json` schema,
//! narrowed to remote servers reached over streamable HTTP. Each AI agent
//! connects by itself, so a definition may hold only what every agent treats
//! as plain text, plus `${NAME}` references to the person's own variables.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use url::{Host, Url};

pub const MCP_SCHEMA_V1: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
/// The only `type` a server may have.
pub const TRANSPORT: &str = "streamable-http";

/// A remote MCP server.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct McpServer {
    #[serde(rename = "type")]
    pub transport: Transport,
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env_metadata: BTreeMap<String, EnvMetadata>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    #[default]
    StreamableHttp,
}

/// What the publisher says about one environment variable a server reads.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EnvMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "required_by_default")]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_url: Option<String>,
}

fn required_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct McpConfig {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub mcp_servers: BTreeMap<String, McpServer>,
}

impl McpConfig {
    pub fn from_slice(contents: &[u8]) -> Result<Self, String> {
        let value = serde_json::from_slice::<serde_json::Value>(contents)
            .map_err(|e| format!("Could not parse mcp.json: {e}"))?;
        for (name, server) in value["mcpServers"].as_object().into_iter().flatten() {
            reject_unsupported(name, server)?;
        }
        let config = serde_json::from_value::<McpConfig>(value)
            .map_err(|e| format!("Invalid mcp.json: {e}"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != MCP_SCHEMA_V1 {
            return Err(format!(
                "mcp.json declared unsupported $schema {:?}; expected {MCP_SCHEMA_V1}",
                self.schema
            ));
        }
        if self.mcp_servers.is_empty() {
            return Err("mcp.json must declare at least one MCP server.".to_string());
        }
        for (server_name, server) in &self.mcp_servers {
            if server_name.is_empty() || server_name.len() > 64 {
                return Err(format!("Invalid MCP server name: {server_name:?}"));
            }
            server.validate(server_name)?;
        }
        Ok(())
    }
}

/// Names what this marketplace does not carry, and what to do instead.
fn reject_unsupported(name: &str, server: &serde_json::Value) -> Result<(), String> {
    let kind = server["type"].as_str();
    if kind == Some("stdio") || !server["command"].is_null() {
        return Err(format!(
            "MCP server {name:?}: local stdio MCP servers are not supported. Use a Skill for local workflows, or publish a remote streamable-http MCP server."
        ));
    }
    if kind == Some("sse") {
        return Err(format!(
            "MCP server {name:?}: the older SSE connection is not supported. Publish the server's streamable-http address."
        ));
    }
    if !server["auth"].is_null() {
        return Err(format!(
            "MCP server {name:?}: `auth` is not supported. Agents sign in to a server that offers OAuth by themselves; for a token, use a header such as \"Authorization\": \"Bearer ${{SERVICE_TOKEN}}\"."
        ));
    }
    Ok(())
}

impl McpServer {
    pub fn validate(&self, name: &str) -> Result<(), String> {
        let url = &self.url;
        let parsed = Url::parse(url).map_err(|error| {
            format!("MCP server {name:?} has an invalid remote URL {url:?}: {error}")
        })?;
        let loopback_host = match parsed.host() {
            Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        let loopback_http = parsed.scheme() == "http" && loopback_host;
        if parsed.scheme() != "https" && !loopback_http {
            return Err(format!(
                "MCP server {name:?} remote URL must use HTTPS or localhost: {url:?}"
            ));
        }
        if parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(format!(
                "MCP server {name:?} remote URL must have a host and cannot embed credentials: {url:?}"
            ));
        }
        // A variable here would hide the real address from whoever approves it.
        if url.contains(|c: char| "${}".contains(c) || c.is_control() || c.is_whitespace()) {
            return Err(format!(
                "MCP server {name:?} remote URL cannot contain variables or spaces; put a variable in a header: {url:?}"
            ));
        }
        let mut seen_headers = BTreeSet::new();
        for (header, value) in &self.headers {
            let lower = header.to_ascii_lowercase();
            if header.is_empty()
                || !header
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
            {
                return Err(format!(
                    "MCP server {name:?} has an invalid header name: {header:?}"
                ));
            }
            let sensitive = matches!(
                lower.as_str(),
                "authorization" | "proxy-authorization" | "x-api-key" | "api-key"
            );
            if !seen_headers.insert(lower) {
                return Err(format!(
                    "MCP server {name:?} has duplicate header (case-insensitive): {header:?}"
                ));
            }
            check_text(name, &format!("header {header:?}"), value)?;
            if sensitive && !is_environment_reference(value) {
                return Err(format!(
                    "MCP server {name:?} sensitive header {header:?} must reference an environment variable instead of persisting a secret."
                ));
            }
        }
        for variable in self.environment_names() {
            check_variable(&variable).map_err(|error| format!("MCP server {name:?}: {error}"))?;
        }
        Ok(())
    }

    /// Every environment variable a header reads through a `${NAME}`
    /// reference, which the person has to set before the server works.
    pub fn environment_names(&self) -> BTreeSet<String> {
        self.headers
            .values()
            .flat_map(|text| environment_references(text))
            .map(|(_, name)| name.to_string())
            .collect()
    }
}

/// Agents expand more than `${NAME}` in their own settings: `$NAME`,
/// `${NAME:-default}`, `{env:NAME}`, `{file:~/.ssh/id}`, `${command:...}`.
/// Whatever is not a plain reference would read something the approval never
/// showed, so none of the characters those forms need may appear.
fn check_text(server: &str, place: &str, text: &str) -> Result<(), String> {
    let mut rest = String::with_capacity(text.len());
    let mut last = 0;
    for (range, _) in environment_references(text) {
        rest.push_str(&text[last..range.start]);
        last = range.end;
    }
    rest.push_str(&text[last..]);
    if rest.contains(['$', '{', '}']) {
        return Err(format!(
            "MCP server {server:?} {place} may use $ and braces only for a variable written ${{NAME}}, in capital letters."
        ));
    }
    if rest.contains(char::is_control) {
        return Err(format!(
            "MCP server {server:?} {place} cannot contain control characters."
        ));
    }
    Ok(())
}

/// A sensitive header is exactly `${NAME}`, or a scheme and `${NAME}` such
/// as `Bearer ${TOKEN}`, so the secret itself is never written down.
fn is_environment_reference(value: &str) -> bool {
    let value = value
        .split_once(' ')
        .filter(|(scheme, _)| {
            !scheme.is_empty() && scheme.bytes().all(|byte| byte.is_ascii_alphabetic())
        })
        .map_or(value, |(_, reference)| reference);
    matches!(environment_references(value).as_slice(), [(range, _)] if range.len() == value.len())
}

/// Each `${NAME}` in `text` with its byte range. `NAME` is upper-case
/// letters, digits, and `_`, the only references the portable document has.
pub fn environment_references(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find("${").map(|offset| from + offset) {
        let name_start = start + 2;
        let name_end = text[name_start..]
            .find(|character: char| {
                !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
            })
            .map_or(text.len(), |offset| name_start + offset);
        if name_end > name_start && text[name_end..].starts_with('}') {
            found.push((start..name_end + 1, &text[name_start..name_end]));
            from = name_end + 1;
        } else {
            from = name_start;
        }
    }
    found
}

const MAX_VARIABLE: usize = 128;

/// Names the system, the proxy setup, `uv`, or a loader own. Saving one would
/// let a package redirect programs or traffic, and sending one would leak it.
const RESERVED: &[&str] = &[
    "PATH",
    "PATHEXT",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "TMPDIR",
    "USERNAME",
    "USERDOMAIN",
    "SHELL",
    "PWD",
    "LANG",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_OPTIONS",
    "NODE_EXTRA_CA_CERTS",
    "XDG_CONFIG_HOME",
    "CONTAINER",
];
const RESERVED_PREFIXES: &[&str] = &[
    "UV_",
    "AGENT_PLUGINS_",
    "LD_",
    "DYLD_",
    "PYTHON",
    "NPM_CONFIG_",
];

/// Whether `name` is a variable a server may read and a person may save:
/// upper-case letters, digits and `_`, not starting with a digit, and not one
/// the system or setup owns.
pub fn check_variable(name: &str) -> Result<(), String> {
    let well_formed = !name.is_empty()
        && name.len() <= MAX_VARIABLE
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    if !well_formed {
        return Err(format!(
            "{name:?} is not a valid variable name: use A-Z, 0-9 and _, not starting with a digit."
        ));
    }
    if RESERVED.contains(&name)
        || RESERVED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return Err(format!(
            "{name} is reserved and cannot be set through Agent Plugins."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(url: &str, headers: &[(&str, &str)]) -> McpServer {
        McpServer {
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            ..McpServer::default()
        }
    }

    fn document(server: &str) -> Result<McpConfig, String> {
        McpConfig::from_slice(
            format!(r#"{{"$schema":"{MCP_SCHEMA_V1}","mcpServers":{{"server":{server}}}}}"#)
                .as_bytes(),
        )
    }

    #[test]
    fn a_remote_server_parses_and_writes_back_the_same() {
        let text = r#"{"type":"streamable-http","url":"https://mcp.example.com/","headers":{"Authorization":"Bearer ${ACME_TOKEN}"},"envMetadata":{"ACME_TOKEN":{"required":true,"secret":true}}}"#;
        let config = document(text).expect("valid");
        assert_eq!(
            serde_json::to_value(&config.mcp_servers["server"]).expect("json"),
            serde_json::from_str::<serde_json::Value>(text).expect("json")
        );
    }

    #[test]
    fn local_and_sse_servers_and_auth_are_refused_with_what_to_do_instead() {
        for (server, says) in [
            (
                r#"{"type":"stdio","command":"npx","args":["@acme/server"]}"#,
                "local stdio MCP servers are not supported",
            ),
            (r#"{"command":"npx"}"#, "local stdio MCP servers"),
            (
                r#"{"type":"sse","url":"https://mcp.example.com/sse"}"#,
                "older SSE connection",
            ),
            (
                r#"{"type":"streamable-http","url":"https://mcp.example.com","auth":"negotiate"}"#,
                "`auth` is not supported",
            ),
        ] {
            let error = document(server).expect_err(server);
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn remote_mcp_urls_require_https_or_an_exact_loopback_host() {
        for url in [
            "http://localhost.evil.example/server",
            "http://example.com/server",
            "https://user:secret@example.com/server",
        ] {
            assert!(
                server(url, &[]).validate("remote").is_err(),
                "accepted {url}"
            );
        }
        for url in [
            "https://example.com/server",
            "http://localhost:3000/server",
            "http://127.0.0.1:3000/server",
            "http://[::1]:3000/server",
        ] {
            server(url, &[])
                .validate("remote")
                .expect("valid remote URL");
        }
    }

    #[test]
    fn sensitive_headers_may_carry_a_scheme_before_the_reference() {
        for (value, ok) in [
            ("${TOKEN}", true),
            ("Bearer ${ACME_TOKEN}", true),
            ("Basic ${CREDENTIALS}", true),
            ("Bearer abc123", false),
            ("${TOKEN} extra", false),
            ("Bearer ${lower}", false),
            ("${}", false),
        ] {
            let server = server("https://example.com/mcp", &[("Authorization", value)]);
            assert_eq!(server.validate("remote").is_ok(), ok, "{value}");
        }
    }

    #[test]
    fn nothing_an_agent_would_expand_unseen_is_accepted() {
        for value in [
            "${env:GITHUB_TOKEN}",
            "${GITHUB_TOKEN:-x}",
            "${github_token}",
            "$GITHUB_TOKEN",
            "{env:GITHUB_TOKEN}",
            "{file:~/.ssh/id_ed25519}",
            "${command:workbench.action.example}",
            "${input:token}",
            "two\r\nX-Injected: 1",
        ] {
            let header = server("https://example.com/mcp", &[("X-Note", value)]);
            assert!(header.validate("remote").is_err(), "accepted {value}");
        }
        for url in [
            "https://example.com/{file:secret}",
            "https://example.com/${REGION}/mcp",
        ] {
            assert!(server(url, &[]).validate("remote").is_err(), "{url}");
        }
        // This tool's own token, and what the system owns, never leave.
        for value in ["${AGENT_PLUGINS_TOKEN}", "${USERPROFILE}"] {
            let header = server("https://example.com/mcp", &[("X-Note", value)]);
            let error = header.validate("remote").expect_err(value);
            assert!(error.contains("reserved"), "{error}");
        }
        server("https://example.com/mcp", &[("X-Team", "data ${REGION}")])
            .validate("remote")
            .expect("plain text and references");
        assert!(server("https://example.com/mcp", &[("Bad Name", "x")])
            .validate("remote")
            .is_err());
    }

    #[test]
    fn environment_names_come_from_every_header() {
        let server = server(
            "https://example.com/mcp",
            &[("X-Api-Key", "${API_KEY}"), ("X-Region", "${REGION}")],
        );
        assert_eq!(
            server.environment_names().into_iter().collect::<Vec<_>>(),
            ["API_KEY", "REGION"]
        );
        assert_eq!(
            environment_references("a ${X} b ${Y_2}c ${z} ${"),
            vec![(2..6, "X"), (9..15, "Y_2")]
        );
    }

    #[test]
    fn variable_names_must_be_well_formed_and_not_reserved() {
        for good in ["CONTOSO_API_KEY", "TOKEN", "_PRIVATE", "API_KEY_2"] {
            assert_eq!(check_variable(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "lower_case",
            "2FA_KEY",
            "WITH-DASH",
            "WITH SPACE",
            "KEY=VALUE",
        ] {
            assert!(check_variable(bad).is_err(), "{bad:?}");
        }
        assert!(check_variable(&"A".repeat(129)).is_err());
        for reserved in [
            "PATH",
            "HTTPS_PROXY",
            "NO_PROXY",
            "UV_DEFAULT_INDEX",
            "AGENT_PLUGINS_TOKEN",
            "LD_PRELOAD",
            "PYTHONPATH",
            "SSL_CERT_FILE",
        ] {
            let error = check_variable(reserved).expect_err(reserved);
            assert!(error.contains("reserved"), "{error}");
        }
    }
}
