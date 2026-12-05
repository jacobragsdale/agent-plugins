//! Proxy variables: both letter cases agree, loopback bypasses the proxy, and
//! the Windows system proxy fills in when no proxy variable is set.

use crate::doctor::{Check, CheckStatus};
use crate::host::Host;
use crate::prepare::Run;

const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "::1"];
const PAIRS: [[&str; 2]; 4] = [
    ["HTTP_PROXY", "http_proxy"],
    ["HTTPS_PROXY", "https_proxy"],
    ["ALL_PROXY", "all_proxy"],
    ["NO_PROXY", "no_proxy"],
];

/// The proxy in the operating system's settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SystemProxy {
    pub http: Option<String>,
    pub https: Option<String>,
    pub no_proxy: Option<String>,
    /// A proxy auto-config script, which is not evaluated.
    pub pac_url: Option<String>,
}

/// Mirrors cases, applies the system proxy when no variable names one, and
/// keeps loopback off the proxy.
pub(crate) fn ensure(host: &mut impl Host, run: &mut Run) {
    mirror_cases(host, run);
    if explicit(host).is_none() {
        if let Some(system) = host.system_proxy() {
            apply_system(host, system, run);
        }
    }
    let (no_proxy, changed) = with_loopback(&value(host, "NO_PROXY").unwrap_or_default());
    if changed {
        set(host, "NO_PROXY", &no_proxy);
        run.action(format!("Set NO_PROXY={no_proxy}"));
    }
}

/// Either case of a pair; the upper case wins when both are set.
fn value(host: &impl Host, upper: &str) -> Option<String> {
    let lower = upper.to_ascii_lowercase();
    host.env(upper).or_else(|| host.env(&lower))
}

fn explicit(host: &impl Host) -> Option<String> {
    ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
        .into_iter()
        .find_map(|name| value(host, name))
}

/// Sets both cases; on Windows they are one variable.
fn set(host: &mut impl Host, upper: &str, value: &str) {
    host.set_env(upper, value);
    if !host.is_windows() {
        host.set_env(&upper.to_ascii_lowercase(), value);
    }
}

fn mirror_cases(host: &mut impl Host, run: &mut Run) {
    if host.is_windows() {
        return;
    }
    for [upper, lower] in PAIRS {
        match (host.env(upper), host.env(lower)) {
            (Some(value), None) => {
                host.set_env(lower, &value);
                run.action(format!("Copied {upper} to {lower}"));
            }
            (None, Some(value)) => {
                host.set_env(upper, &value);
                run.action(format!("Copied {lower} to {upper}"));
            }
            _ => {}
        }
    }
}

fn apply_system(host: &mut impl Host, system: SystemProxy, run: &mut Run) {
    let http = system.http.clone().or_else(|| system.https.clone());
    let https = system.https.or(system.http);
    if let (Some(http), Some(https)) = (http, https) {
        set(host, "HTTP_PROXY", &http);
        set(host, "HTTPS_PROXY", &https);
        run.action(format!(
            "Applied the system proxy (HTTP {}, HTTPS {})",
            redact(&http),
            redact(&https)
        ));
        if let (Some(no_proxy), None) = (system.no_proxy, value(host, "NO_PROXY")) {
            set(host, "NO_PROXY", &no_proxy);
        }
    } else if let Some(pac) = system.pac_url {
        run.warning(format!(
            "Only a proxy auto-config script ({}) is configured; it is not evaluated, so connections go direct. Set HTTPS_PROXY if they must use a proxy.",
            redact(&pac)
        ));
    }
}

/// `existing` with the loopback names added, and whether any were missing.
pub(crate) fn with_loopback(existing: &str) -> (String, bool) {
    let mut entries: Vec<String> = existing
        .split([',', ';'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    let mut changed = false;
    for name in LOOPBACK {
        if !entries.iter().any(|entry| entry.eq_ignore_ascii_case(name)) {
            entries.push(name.to_string());
            changed = true;
        }
    }
    (entries.join(","), changed)
}

/// A proxy URL without its user name and password.
pub(crate) fn redact(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        _ => url.to_string(),
    }
}

/// Whether requests to `host_name` skip the proxy under `no_proxy`.
pub(crate) fn bypassed(no_proxy: &str, host_name: &str) -> bool {
    no_proxy
        .split([',', ';'])
        .map(|entry| entry.trim().trim_start_matches('*').trim_start_matches('.'))
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            entry == "*"
                || host_name.eq_ignore_ascii_case(entry)
                || host_name
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{}", entry.to_ascii_lowercase()))
        })
}

pub(crate) fn check(host: &impl Host) -> Check {
    let mut problems = Vec::new();
    if !host.is_windows() {
        for [upper, lower] in PAIRS {
            match (host.env(upper), host.env(lower)) {
                (Some(a), Some(b)) if a != b => {
                    problems.push(format!("{upper} and {lower} differ"));
                }
                (Some(_), None) | (None, Some(_)) => {
                    problems.push(format!("only one of {upper} and {lower} is set"));
                }
                _ => {}
            }
        }
    }
    let mut invalid = Vec::new();
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        if let Some(url) = value(host, name) {
            let valid = reqwest::Url::parse(&url).is_ok_and(|parsed| {
                matches!(
                    parsed.scheme(),
                    "http" | "https" | "socks5" | "socks5h" | "socks4"
                ) && parsed.host_str().is_some()
            });
            if !valid {
                invalid.push(format!("{name} ({}) is not a proxy URL", redact(&url)));
            }
        }
    }
    if explicit(host).is_some() && with_loopback(&value(host, "NO_PROXY").unwrap_or_default()).1 {
        problems.push("NO_PROXY does not cover localhost, 127.0.0.1 and ::1".to_string());
    }
    let summary = match (value(host, "HTTPS_PROXY"), value(host, "HTTP_PROXY")) {
        (Some(https), _) => format!("HTTPS proxy {}.", redact(&https)),
        (None, Some(http)) => format!("HTTP proxy {}.", redact(&http)),
        (None, None) => "No proxy is set; connections go direct.".to_string(),
    };
    if !invalid.is_empty() {
        return Check::new(
            "proxy",
            CheckStatus::Fail,
            format!("{summary} {}.", invalid.join("; ")),
            Some("Use a full URL such as http://proxy.contoso.internal:8080.".to_string()),
        );
    }
    if problems.is_empty() {
        return Check::new("proxy", CheckStatus::Pass, summary, None);
    }
    Check::new(
        "proxy",
        CheckStatus::Warn,
        format!("{summary} Inconsistent: {}.", problems.join("; ")),
        Some("Run doctor --fix, or set both cases to the same value.".to_string()),
    )
}

/// `ProxyServer` from the Windows Internet settings: one `host:port` for
/// every scheme, or `http=host:port;https=host:port`.
#[cfg(any(test, windows))]
pub(crate) fn parse_windows_server(server: &str) -> (Option<String>, Option<String>) {
    let server = server.trim();
    if server.is_empty() {
        return (None, None);
    }
    if !server.contains('=') {
        let url = normalize(server);
        return (url.clone(), url);
    }
    let (mut http, mut https) = (None, None);
    for part in server.split(';') {
        if let Some((scheme, rest)) = part.split_once('=') {
            match scheme.trim().to_ascii_lowercase().as_str() {
                "http" => http = normalize(rest),
                "https" => https = normalize(rest),
                _ => {}
            }
        }
    }
    (http, https)
}

/// `ProxyOverride`, where `<local>` means names without a dot.
#[cfg(any(test, windows))]
pub(crate) fn parse_windows_override(list: &str) -> Option<String> {
    let mut entries = Vec::new();
    for entry in list.split([';', ',']).map(str::trim) {
        if entry.eq_ignore_ascii_case("<local>") {
            entries.extend(["localhost", "127.0.0.1"].map(str::to_string));
        } else if !entry.is_empty() {
            entries.push(entry.to_string());
        }
    }
    (!entries.is_empty()).then(|| entries.join(","))
}

#[cfg(any(test, windows))]
fn normalize(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else if value.contains("://") {
        Some(value.to_string())
    } else {
        Some(format!("http://{value}"))
    }
}
