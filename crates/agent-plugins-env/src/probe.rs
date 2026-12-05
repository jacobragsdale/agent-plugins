//! A live GET of the PyPI index, with failures told apart by cause.

use std::time::Duration;

use reqwest::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Why a request got no HTTP status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeErrorKind {
    /// The certificate was refused, usually a corporate CA this machine lacks.
    Tls,
    /// The proxy could not be reached or refused the tunnel.
    Proxy,
    Dns,
    Timeout,
    /// The server refused or dropped the connection.
    Connect,
    InvalidUrl,
    Other,
}

impl ProbeErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::Proxy => "proxy",
            Self::Dns => "dns",
            Self::Timeout => "timeout",
            Self::Connect => "connect",
            Self::InvalidUrl => "invalid-url",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct ProbeError {
    pub kind: ProbeErrorKind,
    pub detail: String,
}

impl ProbeError {
    fn new(kind: ProbeErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} error: {}", self.kind.as_str(), self.detail)
    }
}

/// GETs `url` and returns the final status. Only HTTPS is allowed, except
/// plain HTTP to this machine, which never goes through a proxy.
pub(crate) fn get(url: &str) -> Result<u16, ProbeError> {
    let parsed = Url::parse(url)
        .map_err(|error| ProbeError::new(ProbeErrorKind::InvalidUrl, error.to_string()))?;
    let host_name = parsed.host_str().unwrap_or_default().to_string();
    let loopback = is_loopback(&host_name);
    match parsed.scheme() {
        "https" => {}
        "http" if loopback => {}
        scheme => {
            return Err(ProbeError::new(
                ProbeErrorKind::InvalidUrl,
                format!("the index must use https, not {scheme}"),
            ))
        }
    }
    let mut builder = reqwest::blocking::Client::builder()
        .use_preconfigured_tls(tls()?)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("agent-plugins-env/", env!("CARGO_PKG_VERSION")));
    if loopback {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|error| ProbeError::new(ProbeErrorKind::Other, causes(&error)))?;
    let proxy = (!loopback).then(|| proxy_for(&parsed)).flatten();
    client
        .get(parsed)
        .header(reqwest::header::ACCEPT, "text/html")
        .send()
        .map(|response| response.status().as_u16())
        .map_err(|error| classify(&error, proxy.as_deref()))
}

fn is_loopback(host_name: &str) -> bool {
    let bare = host_name.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The proxy reqwest will use for `url`, from the environment.
fn proxy_for(url: &Url) -> Option<String> {
    let read = |name: &str| {
        std::env::var(name)
            .or_else(|_| std::env::var(name.to_ascii_lowercase()))
            .ok()
            .filter(|value| !value.trim().is_empty())
    };
    let no_proxy = read("NO_PROXY").unwrap_or_default();
    if crate::proxy::bypassed(&no_proxy, url.host_str().unwrap_or_default()) {
        return None;
    }
    let scheme_var = if url.scheme() == "https" {
        "HTTPS_PROXY"
    } else {
        "HTTP_PROXY"
    };
    read(scheme_var).or_else(|| read("ALL_PROXY"))
}

/// Certificate checks done by the operating system, as a browser does them,
/// so a corporate root CA in the system store is trusted.
fn tls() -> Result<rustls::ClientConfig, ProbeError> {
    use rustls_platform_verifier::BuilderVerifierExt;
    rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(BuilderVerifierExt::with_platform_verifier)
    .map(|builder| builder.with_no_client_auth())
    .map_err(|error| {
        ProbeError::new(
            ProbeErrorKind::Tls,
            format!("could not set up certificate checks: {error}"),
        )
    })
}

fn classify(error: &reqwest::Error, proxy: Option<&str>) -> ProbeError {
    let detail = causes(error);
    let lower = detail.to_ascii_lowercase();
    if let Some(tls) = tls_error(error) {
        let reason = match tls {
            rustls::Error::InvalidCertificate(reason) => certificate_reason(reason),
            other => other.to_string(),
        };
        return ProbeError::new(ProbeErrorKind::Tls, reason);
    }
    if lower.contains("certificate") {
        return ProbeError::new(ProbeErrorKind::Tls, detail);
    }
    let via = |kind| {
        let proxy = crate::proxy::redact(proxy.unwrap_or_default());
        ProbeError::new(kind, format!("via proxy {proxy}: {detail}"))
    };
    if lower.contains("tunnel") || lower.contains("proxy") {
        return via(ProbeErrorKind::Proxy);
    }
    if error.is_timeout() {
        return ProbeError::new(ProbeErrorKind::Timeout, detail);
    }
    let dns = [
        "dns error",
        "failed to lookup",
        "name or service not known",
        "no such host",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    match (dns, error.is_connect(), proxy.is_some()) {
        (true, _, true) | (_, true, true) => via(ProbeErrorKind::Proxy),
        (true, _, false) => ProbeError::new(ProbeErrorKind::Dns, detail),
        (false, true, false) => ProbeError::new(ProbeErrorKind::Connect, detail),
        _ => ProbeError::new(ProbeErrorKind::Other, detail),
    }
}

/// Each distinct message in the chain, outermost first; the actionable cause
/// (a refused connection, an unknown host) comes last.
fn causes(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut next = Some(error);
    while let Some(current) = next {
        let text = current.to_string();
        if !parts.iter().any(|part| part.contains(&text)) {
            parts.push(text);
        }
        next = current.source();
    }
    parts.join(": ")
}

/// The TLS error in the chain. It arrives inside `io::Error`s, whose
/// `source()` skips the error they wrap, so those are unwrapped too.
fn tls_error<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    if let Some(tls) = error.downcast_ref::<rustls::Error>() {
        return Some(tls);
    }
    if let Some(inner) = error
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
    {
        return tls_error(inner);
    }
    error.source().and_then(tls_error)
}

fn certificate_reason(reason: &rustls::CertificateError) -> String {
    use rustls::CertificateError::*;
    match reason {
        UnknownIssuer => {
            "the certificate comes from an authority this machine does not trust".to_string()
        }
        Expired | ExpiredContext { .. } => "the certificate has expired".to_string(),
        NotValidYet | NotValidYetContext { .. } => "the certificate is not valid yet".to_string(),
        NotValidForName | NotValidForNameContext { .. } => {
            "the certificate was issued for a different server".to_string()
        }
        Revoked => "the certificate has been revoked".to_string(),
        other => format!("the certificate could not be verified: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_only_for_this_machine() {
        let error = get("http://artifacts.contoso.internal/api/pypi/simple/").expect_err("refused");
        assert_eq!(error.kind, ProbeErrorKind::InvalidUrl);
        assert!(is_loopback("127.0.0.1"));
        assert!(is_loopback("[::1]"));
        assert!(is_loopback("LOCALHOST"));
        assert!(!is_loopback("artifacts.contoso.internal"));
    }
}
