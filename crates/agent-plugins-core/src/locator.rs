//! The marketplace address, and canonical HTTPS download URLs.

/// Marketplace server base URL when no fleet policy names one. The catalog
/// lives at `/api/v2/catalog`. Empty disables the marketplace.
// PORT: set to the company marketplace URL when building for work.
pub const MARKETPLACE_URL: &str = "https://marketplace.contoso.internal";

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

/// Where the effective marketplace URL came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketplaceUrlSource {
    Policy,
    Env,
    Builtin,
}

impl MarketplaceUrlSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Env => "env",
            Self::Builtin => "builtin",
        }
    }
}

/// The marketplace base URL without a trailing slash plus its source, or
/// `None` when disabled. The first of these wins:
/// 1. in a development build, `AGENT_PLUGINS_MARKETPLACE_URL`, so a developer
///    can point the app at a local server whatever the machine's policy;
/// 2. the Windows `MarketplaceUrl` fleet policy, so a user variable cannot
///    steer a managed PC to another server;
/// 3. `AGENT_PLUGINS_MARKETPLACE_URL`, in release builds too: containers, CI
///    runners, and sandbox VMs have no policy and name their marketplace so;
/// 4. the built-in address.
pub fn marketplace_base_url_with_source() -> Option<(&'static str, MarketplaceUrlSource)> {
    static URL: std::sync::OnceLock<Option<(String, MarketplaceUrlSource)>> =
        std::sync::OnceLock::new();
    URL.get_or_init(|| {
        cfg!(debug_assertions)
            .then(env_url)
            .flatten()
            .map(|url| (url, MarketplaceUrlSource::Env))
            .or_else(|| policy_url("MarketplaceUrl").map(|url| (url, MarketplaceUrlSource::Policy)))
            .or_else(|| env_url().map(|url| (url, MarketplaceUrlSource::Env)))
            .or_else(|| {
                let url = MARKETPLACE_URL.trim().trim_end_matches('/');
                (!url.is_empty()).then(|| (url.to_string(), MarketplaceUrlSource::Builtin))
            })
    })
    .as_ref()
    .map(|(url, source)| (url.as_str(), *source))
}

/// The marketplace base URL without a trailing slash, or `None` when disabled.
pub fn marketplace_base_url() -> Option<&'static str> {
    marketplace_base_url_with_source().map(|(url, _)| url)
}

/// Where a person downloads a newer client: the `DownloadUrl` policy, else the
/// marketplace's own download section.
pub fn download_url() -> Option<&'static str> {
    static URL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        policy_url("DownloadUrl")
            .or_else(|| marketplace_base_url().map(|base| format!("{base}/installed")))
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

pub use agent_plugins_package::hash::{hex_encode, sha256_hex};
pub fn canonicalize_artifact_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || input.contains('\\')
    {
        return Err(artifact_url_error("The URL contains an invalid character."));
    }
    let mut parsed =
        url::Url::parse(input).map_err(|_| artifact_url_error("Use an https:// URL."))?;
    // A marketplace that AGENT_PLUGINS_MARKETPLACE_URL names over HTTP (on
    // localhost, or anywhere in a development build) is read over HTTP.
    let development = parsed.scheme() == "http"
        && marketplace_base_url().is_some_and(|base| {
            input
                .to_ascii_lowercase()
                .starts_with(&format!("{}/", base.to_ascii_lowercase()))
        });
    if parsed.scheme() != "https" && !development {
        return Err(artifact_url_error(
            "Only https:// URLs are supported. HTTP, including LAN Nexus, is not accepted.",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.host_str().is_none() {
        return Err(artifact_url_error(
            "Artifact URLs may not contain credentials or an empty host.",
        ));
    }
    let path = parsed.path().trim_end_matches('/').to_string();
    if path.is_empty() {
        return Err(artifact_url_error("The URL must include a path."));
    }
    if parsed.query() == Some("") {
        return Err(artifact_url_error("The URL has an empty query string."));
    }
    parsed.set_fragment(None);
    parsed.set_path(&path);
    Ok(parsed.into())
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
