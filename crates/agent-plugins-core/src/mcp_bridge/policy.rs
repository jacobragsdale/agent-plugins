//! Which hosts may receive the user's corporate sign-in.

use url::Url;

/// Comma- or semicolon-separated host patterns, used where no machine
/// policy is set (Linux, WSL, development).
pub const ALLOWED_AUTH_DOMAINS_ENV: &str = "AGENT_PLUGINS_ALLOWED_AUTH_DOMAINS";

#[cfg(windows)]
const POLICY_KEY: &str = r"Software\Policies\AgentPlugins";
#[cfg(windows)]
const POLICY_VALUE: &str = "AllowedAuthDomains";

/// The IT allowlist for automatic `Negotiate` and Entra sign-in. Each entry
/// is an exact host (`mcp.contoso.internal`) or a suffix pattern
/// (`*.contoso.internal`, which matches hosts under that domain but not the
/// domain itself).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BridgePolicy {
    pub allowed_auth_domains: Vec<String>,
}

impl BridgePolicy {
    /// On Windows, `HKLM\Software\Policies\AgentPlugins\AllowedAuthDomains`
    /// (`REG_SZ` list or `REG_MULTI_SZ`) when IT has set it: a machine policy
    /// is authoritative, so a user variable cannot widen it. Otherwise
    /// [`ALLOWED_AUTH_DOMAINS_ENV`].
    pub fn from_system() -> Self {
        Self::from_system_with_source().0
    }

    /// Same as [`Self::from_system`], also reporting where the list came from
    /// (`"policy"`, `"env"`, or `"unset"`).
    pub fn from_system_with_source() -> (Self, &'static str) {
        #[cfg(windows)]
        {
            if let Some(allowed_auth_domains) = machine_policy() {
                return (
                    Self {
                        allowed_auth_domains,
                    },
                    "policy",
                );
            }
        }
        match std::env::var(ALLOWED_AUTH_DOMAINS_ENV) {
            Ok(value) if !value.trim().is_empty() => (
                Self {
                    allowed_auth_domains: parse_domain_list(&value),
                },
                "env",
            ),
            _ => (
                Self {
                    allowed_auth_domains: Vec::new(),
                },
                "unset",
            ),
        }
    }

    /// Whether `url` may receive a sign-in token: HTTPS, no embedded
    /// credentials, and a host the allowlist names.
    pub fn allows(&self, url: &Url) -> bool {
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.allowed_auth_domains
            .iter()
            .any(|pattern| host_matches(&host, pattern))
    }
}

fn host_matches(host: &str, pattern: &str) -> bool {
    let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    let suffix = pattern
        .strip_prefix("*.")
        .or_else(|| pattern.strip_prefix('.'));
    match suffix {
        // A label boundary is required, so `evil-contoso.internal` does not
        // match `*.contoso.internal`.
        Some(suffix) if !suffix.is_empty() && !suffix.contains('*') => host
            .strip_suffix(suffix)
            .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')),
        Some(_) => false,
        None => !pattern.is_empty() && !pattern.contains('*') && host == pattern,
    }
}

/// Splits a policy value on commas, semicolons, and whitespace.
pub fn parse_domain_list(text: &str) -> Vec<String> {
    text.split(|character: char| character == ',' || character == ';' || character.is_whitespace())
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(windows)]
fn machine_policy() -> Option<Vec<String>> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(POLICY_KEY)
        .ok()?;
    let entries = key
        .get_value::<Vec<String>, _>(POLICY_VALUE)
        .or_else(|_| {
            key.get_value::<String, _>(POLICY_VALUE)
                .map(|value| vec![value])
        })
        .ok()?;
    Some(
        entries
            .iter()
            .flat_map(|entry| parse_domain_list(entry.as_str()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(entries: &[&str]) -> BridgePolicy {
        BridgePolicy {
            allowed_auth_domains: entries.iter().map(|entry| entry.to_string()).collect(),
        }
    }

    fn allows(policy: &BridgePolicy, url: &str) -> bool {
        policy.allows(&Url::parse(url).expect("url"))
    }

    #[test]
    fn suffix_patterns_match_hosts_under_the_domain_only() {
        let policy = policy(&["*.contoso.internal"]);
        assert!(allows(&policy, "https://mcp.contoso.internal/warehouse"));
        assert!(allows(&policy, "https://a.b.CONTOSO.internal./x"));
        assert!(allows(&policy, "https://mcp.contoso.internal:8443/x"));
        assert!(!allows(&policy, "https://contoso.internal/x"));
        assert!(!allows(&policy, "https://evil-contoso.internal/x"));
        assert!(!allows(
            &policy,
            "https://evil-contoso.internal.example.com/x"
        ));
        assert!(!allows(
            &policy,
            "https://mcp.contoso.internal.example.com/x"
        ));
    }

    #[test]
    fn exact_hosts_match_only_themselves() {
        let policy = policy(&["mcp.contoso.internal"]);
        assert!(allows(&policy, "https://mcp.contoso.internal/warehouse"));
        assert!(!allows(&policy, "https://x.mcp.contoso.internal/"));
        assert!(!allows(&policy, "https://other.contoso.internal/"));
    }

    #[test]
    fn plain_http_and_embedded_credentials_never_get_a_token() {
        let policy = policy(&["*.contoso.internal", "127.0.0.1"]);
        assert!(!allows(&policy, "http://mcp.contoso.internal/warehouse"));
        assert!(!allows(&policy, "http://127.0.0.1:8080/mcp"));
        assert!(!allows(&policy, "https://user:pw@mcp.contoso.internal/"));
        assert!(allows(&policy, "https://127.0.0.1:8080/mcp"));
    }

    #[test]
    fn wildcards_elsewhere_and_empty_policies_match_nothing() {
        for entries in [&[][..], &["*"], &["*."], &["mcp.*.internal"], &[""]] {
            assert!(
                !allows(&policy(entries), "https://mcp.contoso.internal/"),
                "{entries:?}"
            );
        }
    }

    #[test]
    fn policy_lists_split_on_commas_semicolons_and_spaces() {
        assert_eq!(
            parse_domain_list(
                " *.contoso.internal;mcp.contoso-labs.internal , data.contoso.internal\n"
            ),
            [
                "*.contoso.internal",
                "mcp.contoso-labs.internal",
                "data.contoso.internal"
            ]
        );
    }
}
