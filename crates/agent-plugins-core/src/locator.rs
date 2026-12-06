//! The marketplace address, and canonical HTTPS download URLs.

use sha2::{Digest, Sha256};
use std::fmt::Write as _;

/// Marketplace server base URL when no fleet policy names one. The catalog
/// lives at `/api/v2/catalog`. Empty disables the marketplace.
pub const MARKETPLACE_URL: &str = "https://marketplace.ragsdale.dev";

/// A fleet setting IT sets under `Software\Policies\AgentPlugins`, the
/// machine's value first, then the user's, so one build serves any company.
#[cfg(windows)]
pub fn policy_value<T: winreg::types::FromRegValue>(name: &str) -> Option<T> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .find_map(|root| {
            winreg::RegKey::predef(root)
                .open_subkey(r"Software\Policies\AgentPlugins")
                .ok()?
                .get_value::<T, _>(name)
                .ok()
        })
}

fn policy_url(name: &str) -> Option<String> {
    #[cfg(windows)]
    let value = policy_value::<String>(name);
    #[cfg(not(windows))]
    let value: Option<String> = {
        let _ = name;
        None
    };
    let value = value?.trim().trim_end_matches('/').to_string();
    match url::Url::parse(&value) {
        Ok(url) if url.scheme() == "https" && url.host_str().is_some() => Some(value),
        _ => {
            eprintln!("Ignored the {name} policy: {value:?} is not an https address.");
            None
        }
    }
}

/// Names the marketplace for containers, CI runners, sandbox VMs, and
/// development builds.
pub const MARKETPLACE_URL_ENV: &str = "AGENT_PLUGINS_MARKETPLACE_URL";

/// `AGENT_PLUGINS_MARKETPLACE_URL`, when it names a marketplace this build
/// may talk to (see [`accepted_env_url`]).
fn env_url() -> Option<String> {
    let value = std::env::var(MARKETPLACE_URL_ENV).ok()?;
    let accepted = accepted_env_url(&value, cfg!(debug_assertions));
    if accepted.is_none() && !value.trim().is_empty() {
        eprintln!(
            "Ignored {MARKETPLACE_URL_ENV}: {value:?} is not an https address (plain http only for localhost)."
        );
    }
    accepted
}

/// The base URL `value` names, without a trailing slash: an `https://`
/// address, or `http://` on a loopback host (a marketplace on the same
/// machine, such as a test server). A development build also takes plain
/// `http://` elsewhere, for a marketplace in a local container network.
/// Credentials in the address are refused.
pub fn accepted_env_url(value: &str, development: bool) -> Option<String> {
    let value = value.trim().trim_end_matches('/');
    let url = url::Url::parse(value).ok()?;
    let loopback = matches!(url.host_str()?, "localhost" | "127.0.0.1" | "[::1]");
    let allowed = match url.scheme() {
        "https" => true,
        "http" => loopback || development,
        _ => false,
    };
    (allowed && url.username().is_empty() && url.password().is_none()).then(|| value.to_string())
}

/// The marketplace base URL without a trailing slash, or `None` when
/// disabled. The first of these wins:
/// 1. in a development build, `AGENT_PLUGINS_MARKETPLACE_URL`, so a developer
///    can point the app at a local server whatever the machine's policy;
/// 2. the Windows `MarketplaceUrl` fleet policy, so a user variable cannot
///    steer a managed PC to another server;
/// 3. `AGENT_PLUGINS_MARKETPLACE_URL`, in release builds too: containers, CI
///    runners, and sandbox VMs have no policy and name their marketplace so;
/// 4. the built-in address.
pub fn marketplace_base_url() -> Option<&'static str> {
    static URL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        cfg!(debug_assertions)
            .then(env_url)
            .flatten()
            .or_else(|| policy_url("MarketplaceUrl"))
            .or_else(env_url)
            .or_else(|| {
                let url = MARKETPLACE_URL.trim().trim_end_matches('/');
                (!url.is_empty()).then(|| url.to_string())
            })
    })
    .as_deref()
}

/// Where a person downloads a newer client: the `DownloadUrl` policy, else the
/// marketplace's own download section.
pub fn download_url() -> Option<&'static str> {
    static URL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        policy_url("DownloadUrl")
            .or_else(|| marketplace_base_url().map(|base| format!("{base}/#download")))
    })
    .as_deref()
}

/// True when `url` is served by the marketplace server (same scheme, host, and port).
pub fn is_marketplace_url(url: &str) -> bool {
    let Some(base) = marketplace_base_url() else {
        return false;
    };
    let (Ok(base), Ok(candidate)) = (url::Url::parse(base), url::Url::parse(url)) else {
        return false;
    };
    base.scheme() == candidate.scheme()
        && base.host_str().map(str::to_ascii_lowercase)
            == candidate.host_str().map(str::to_ascii_lowercase)
        && base.port_or_known_default() == candidate.port_or_known_default()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut encoded, "{byte:02x}").expect("writing to a String cannot fail");
    }
    encoded
}

pub fn canonicalize_artifact_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    let (scheme, remainder) = input
        .split_once("://")
        .ok_or_else(|| artifact_url_error("Use an https:// URL."))?;
    // A marketplace that AGENT_PLUGINS_MARKETPLACE_URL names over HTTP (on
    // localhost, or anywhere in a development build) is read over HTTP.
    let development = scheme.eq_ignore_ascii_case("http")
        && marketplace_base_url().is_some_and(|base| {
            input
                .to_ascii_lowercase()
                .starts_with(&format!("{}/", base.to_ascii_lowercase()))
        });
    if !scheme.eq_ignore_ascii_case("https") && !development {
        return Err(artifact_url_error(
            "Only https:// URLs are supported. HTTP, including LAN Nexus, is not accepted.",
        ));
    }
    if remainder.is_empty()
        || remainder
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
        || remainder.contains('\\')
    {
        return Err(artifact_url_error("The URL contains an invalid character."));
    }
    let remainder = remainder
        .split_once('#')
        .map_or(remainder, |(without_fragment, _)| without_fragment);
    let (authority, path_and_query) = remainder
        .split_once('/')
        .ok_or_else(|| artifact_url_error("The URL must include a path."))?;
    if authority.is_empty() || authority.contains('@') {
        return Err(artifact_url_error(
            "Artifact URLs may not contain credentials or an empty host.",
        ));
    }
    if path_and_query.is_empty() {
        return Err(artifact_url_error("The URL must include a path."));
    }
    let (path, query) = path_and_query
        .split_once('?')
        .map_or((path_and_query, None), |(path, query)| (path, Some(query)));
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        return Err(artifact_url_error("The URL must include a path."));
    }
    let (host, port) = canonical_host_and_port(authority)?;
    let mut canonical = format!("{}://{host}", if development { "http" } else { "https" });
    if let Some(port) = port {
        canonical.push(':');
        canonical.push_str(port);
    }
    canonical.push('/');
    canonical.push_str(path);
    if let Some(query) = query {
        if query.is_empty() {
            return Err(artifact_url_error("The URL has an empty query string."));
        }
        canonical.push('?');
        canonical.push_str(query);
    }
    Ok(canonical)
}

fn canonical_host_and_port(host_port: &str) -> Result<(String, Option<&str>), String> {
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let closing = bracketed
            .find(']')
            .ok_or_else(|| artifact_url_error("The URL has an invalid IPv6 host."))?;
        let host_end = closing + 1;
        let host = &host_port[..=host_end];
        let suffix = &host_port[host_end + 1..];
        let port = if suffix.is_empty() {
            None
        } else {
            Some(
                suffix
                    .strip_prefix(':')
                    .ok_or_else(|| artifact_url_error("The URL has an invalid host."))?,
            )
        };
        (host, port)
    } else {
        if host_port.matches(':').count() > 1 {
            return Err(artifact_url_error(
                "IPv6 hosts must be enclosed in brackets.",
            ));
        }
        host_port
            .rsplit_once(':')
            .map_or((host_port, None), |(host, port)| (host, Some(port)))
    };
    if host.is_empty()
        || host == "[]"
        || host
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
        || host.contains(['/', '@', '%'])
    {
        return Err(artifact_url_error("The URL has an invalid host."));
    }
    let port = match port {
        Some(port) => {
            let parsed = port
                .parse::<u16>()
                .map_err(|_| artifact_url_error("The URL has an invalid port."))?;
            if parsed == 0 {
                return Err(artifact_url_error("The URL has an invalid port."));
            }
            (parsed != 443).then_some(port)
        }
        None => None,
    };
    Ok((host.to_ascii_lowercase(), port))
}

fn artifact_url_error(detail: &str) -> String {
    format!("Invalid artifact URL. {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_urls_are_canonical_https_without_credentials() {
        assert_eq!(
            canonicalize_artifact_url(
                "HTTPS://Packages.Contoso.Internal:443/repository/raw/acme.zip?download=1#ignored",
            )
            .expect("canonical"),
            "https://packages.contoso.internal/repository/raw/acme.zip?download=1"
        );
        assert!(canonicalize_artifact_url(
            "http://packages.contoso.internal/repository/raw/acme.zip"
        )
        .expect_err("http")
        .contains("https://"));
        assert!(canonicalize_artifact_url(
            "https://user:token@packages.contoso.internal/repository/raw/acme.zip"
        )
        .expect_err("userinfo")
        .contains("credentials"));
    }

    #[test]
    fn the_marketplace_variable_takes_https_or_a_server_on_this_machine() {
        let accepted = |value: &str, development| accepted_env_url(value, development);
        assert_eq!(
            accepted(" https://marketplace.contoso.internal/ ", false).as_deref(),
            Some("https://marketplace.contoso.internal")
        );
        assert_eq!(
            accepted("http://127.0.0.1:8080", false).as_deref(),
            Some("http://127.0.0.1:8080")
        );
        assert_eq!(
            accepted("http://localhost:5000/", false).as_deref(),
            Some("http://localhost:5000")
        );
        // A release build never sends a sign-in over plain HTTP to another host.
        assert_eq!(accepted("http://marketplace.contoso.internal", false), None);
        assert_eq!(
            accepted("http://marketplace:8080", true).as_deref(),
            Some("http://marketplace:8080")
        );
        assert_eq!(
            accepted("https://user:secret@marketplace.contoso.internal", false),
            None
        );
        assert_eq!(accepted("ftp://marketplace.contoso.internal", false), None);
        assert_eq!(accepted("", false), None);
    }
}
