//! Read-only, credential-stripped proxy inspection for `doctor`.

use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySnapshot {
    pub https_proxy: Option<String>,
    pub http_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub windows_proxy_enable: Option<bool>,
    pub windows_proxy_server: Option<String>,
    pub windows_proxy_override: Option<String>,
    pub auto_config_url: Option<String>,
    pub marketplace_bypassed_by_no_proxy: bool,
    pub pac_configured: bool,
}

impl ProxySnapshot {
    /// Captures proxy settings from the environment and (on Windows) the
    /// user's Internet Settings registry key, stripping any embedded
    /// `user:pass@` credentials before returning.
    pub fn from_system(marketplace_url: Option<&str>) -> Self {
        let https_proxy = env_var_ci("HTTPS_PROXY").map(|v| sanitize_proxy_value(&v));
        let http_proxy = env_var_ci("HTTP_PROXY").map(|v| sanitize_proxy_value(&v));
        let all_proxy = env_var_ci("ALL_PROXY").map(|v| sanitize_proxy_value(&v));
        let no_proxy = env_var_ci("NO_PROXY");

        let (windows_proxy_enable, windows_proxy_server, windows_proxy_override, auto_config_url) =
            windows_internet_settings();

        let pac_configured = auto_config_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty());

        let marketplace_bypassed_by_no_proxy = marketplace_url.is_some_and(|url| {
            let Ok(parsed) = url::Url::parse(url) else {
                return false;
            };
            let Some(host) = parsed.host_str() else {
                return false;
            };
            let port = parsed.port_or_known_default();
            let bypassed_env = no_proxy
                .as_deref()
                .is_some_and(|list| host_bypassed_by_no_proxy(host, port, list));
            let bypassed_win = windows_proxy_enable == Some(true)
                && windows_proxy_override
                    .as_deref()
                    .is_some_and(|list| host_bypassed_by_windows_override(host, port, list));
            bypassed_env || bypassed_win
        });

        Self {
            https_proxy,
            http_proxy,
            all_proxy,
            no_proxy,
            windows_proxy_enable,
            windows_proxy_server,
            windows_proxy_override,
            auto_config_url,
            marketplace_bypassed_by_no_proxy,
            pac_configured,
        }
    }

    pub fn has_static_proxy(&self) -> bool {
        self.https_proxy.is_some()
            || self.http_proxy.is_some()
            || self.all_proxy.is_some()
            || (self.windows_proxy_enable == Some(true) && self.windows_proxy_server.is_some())
    }
}

fn env_var_ci(upper_name: &str) -> Option<String> {
    let lower_name = upper_name.to_ascii_lowercase();
    std::env::var(upper_name)
        .ok()
        .or_else(|| std::env::var(&lower_name).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Strips any embedded `user:pass@` or `user@` credentials from proxy URLs or
/// semicolon-separated Windows `ProxyServer` strings (`http=...;https=...`).
pub fn sanitize_proxy_value(raw: &str) -> String {
    raw.split(';')
        .map(sanitize_proxy_segment)
        .collect::<Vec<_>>()
        .join(";")
}

fn sanitize_proxy_segment(segment: &str) -> String {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let scheme_pos = trimmed.find("://");
    let slash_pos = trimmed.find('/');
    // Handle Windows `proto=host:port` prefixes like `https=user:pw@proxy:3128`.
    let (prefix, rest) = match trimmed.find('=') {
        Some(eq) if scheme_pos.is_none_or(|s| eq < s) && slash_pos.is_none_or(|s| eq < s) => {
            (&trimmed[..=eq], &trimmed[eq + 1..])
        }
        _ => ("", trimmed),
    };
    let (scheme, after_scheme) = match rest.find("://") {
        Some(pos) => (&rest[..pos + 3], &rest[pos + 3..]),
        None => ("", rest),
    };
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let suffix = &after_scheme[authority_end..];
    let clean_authority = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    format!("{prefix}{scheme}{clean_authority}{suffix}")
}

/// Checks standard `NO_PROXY` rules (comma-separated entries: `*`, exact host,
/// `.suffix`, or `suffix` on a label boundary, with optional `:port`).
pub fn host_bypassed_by_no_proxy(host: &str, port: Option<u16>, no_proxy: &str) -> bool {
    let host = normalize_host(host);
    for entry in no_proxy.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return true;
        }
        let (pattern_host, pattern_port) = split_host_port(entry);
        if let Some(expected_port) = pattern_port {
            if port != Some(expected_port) {
                continue;
            }
        }
        let pattern = normalize_host(pattern_host);
        if pattern.is_empty() {
            continue;
        }
        if let Some(suffix) = pattern.strip_prefix('.') {
            if host == suffix
                || host
                    .strip_suffix(suffix)
                    .is_some_and(|rest| rest.ends_with('.'))
            {
                return true;
            }
        } else if host == pattern
            || host
                .strip_suffix(&pattern)
                .is_some_and(|rest| rest.ends_with('.'))
        {
            return true;
        }
    }
    false
}

/// Checks Windows `ProxyOverride` rules (semicolon-separated entries, including
/// `<local>` for dotless hostnames and `*` wildcards such as `*.contoso.test`).
pub fn host_bypassed_by_windows_override(
    host: &str,
    port: Option<u16>,
    proxy_override: &str,
) -> bool {
    let host = normalize_host(host);
    for entry in proxy_override.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.eq_ignore_ascii_case("<local>") {
            if !host.contains('.') {
                return true;
            }
            continue;
        }
        // Strip optional scheme prefix (e.g. `https://*.contoso.test`).
        let entry = entry.split_once("://").map_or(entry, |(_, rest)| rest);
        let (pattern_host, pattern_port) = split_host_port(entry);
        if let Some(expected_port) = pattern_port {
            if port != Some(expected_port) {
                continue;
            }
        }
        let pattern = normalize_host(pattern_host);
        if wildcard_matches(&pattern, &host) {
            return true;
        }
    }
    false
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn split_host_port(entry: &str) -> (&str, Option<u16>) {
    if let Some(rest) = entry.strip_prefix('[') {
        if let Some((addr, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
            return (addr, port);
        }
    }
    if let Some((host, port_str)) = entry.rsplit_once(':') {
        if !host.contains(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return (host, Some(port));
            }
        }
    }
    (entry, None)
}

fn wildcard_matches(pattern: &str, text: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == text
            || pattern.strip_prefix('.').is_some_and(|suffix| {
                text == suffix
                    || text
                        .strip_suffix(suffix)
                        .is_some_and(|rest| rest.ends_with('.'))
            });
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut remainder = text;
    for (idx, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if idx == 0 {
            let Some(next) = remainder.strip_prefix(part) else {
                return false;
            };
            remainder = next;
        } else if idx == parts.len() - 1 {
            return remainder.ends_with(part);
        } else {
            let Some(pos) = remainder.find(part) else {
                return false;
            };
            remainder = &remainder[pos + part.len()..];
        }
    }
    true
}

#[cfg(windows)]
fn windows_internet_settings() -> (Option<bool>, Option<String>, Option<String>, Option<String>) {
    let Ok(key) = super::windows::hkcu()
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
    else {
        return (None, None, None, None);
    };
    let read_str = |name: &str| {
        key.get_value::<String, _>(name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let proxy_enable = key.get_value::<u32, _>("ProxyEnable").ok().map(|v| v != 0);
    let proxy_server = read_str("ProxyServer").map(|v| sanitize_proxy_value(&v));
    let proxy_override = read_str("ProxyOverride");
    let auto_config_url = read_str("AutoConfigURL").map(|v| sanitize_proxy_value(&v));
    (proxy_enable, proxy_server, proxy_override, auto_config_url)
}

#[cfg(not(windows))]
fn windows_internet_settings() -> (Option<bool>, Option<String>, Option<String>, Option<String>) {
    (None, None, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_credentials_from_proxy_urls_and_windows_strings() {
        assert_eq!(
            sanitize_proxy_value("http://alice:s3cr3t@proxy.corp.test:3128"),
            "http://proxy.corp.test:3128"
        );
        assert_eq!(
            sanitize_proxy_value("http://alice:p@ss@proxy.corp.test:3128/pac"),
            "http://proxy.corp.test:3128/pac"
        );
        assert_eq!(
            sanitize_proxy_value("http=u:p@p1.corp.test:8080;https=u2:p2@p2.corp.test:8443"),
            "http=p1.corp.test:8080;https=p2.corp.test:8443"
        );
        assert_eq!(
            sanitize_proxy_value("https://pac.corp.test/proxy.pac?user=a@b"),
            "https://pac.corp.test/proxy.pac?user=a@b"
        );
        assert_eq!(
            sanitize_proxy_value("proxy.corp.test:3128"),
            "proxy.corp.test:3128"
        );
    }

    #[test]
    fn matches_no_proxy_and_windows_proxy_override() {
        assert!(host_bypassed_by_no_proxy(
            "marketplace.contoso.test",
            Some(9443),
            "localhost,.contoso.test"
        ));
        assert!(host_bypassed_by_no_proxy(
            "marketplace.contoso.test",
            Some(9443),
            "marketplace.contoso.test:9443"
        ));
        assert!(!host_bypassed_by_no_proxy(
            "marketplace.contoso.test",
            Some(443),
            "marketplace.contoso.test:9443"
        ));
        assert!(!host_bypassed_by_no_proxy(
            "evilcontoso.test",
            Some(443),
            "contoso.test"
        ));
        assert!(host_bypassed_by_no_proxy("anything.example", None, "*"));

        assert!(host_bypassed_by_windows_override(
            "marketplace.contoso.test",
            Some(9443),
            "*.contoso.test;<local>"
        ));
        assert!(host_bypassed_by_windows_override(
            "intranet",
            Some(443),
            "<local>"
        ));
        assert!(!host_bypassed_by_windows_override(
            "marketplace.contoso.test",
            Some(443),
            "<local>"
        ));
    }
}
