//! Marketplace server client: identity headers, health, index, and events.
//!
//! Every request to a marketplace URL carries the caller's identity. On a
//! domain-joined Windows host that is a Kerberos `Negotiate` token for
//! `HTTP/<server host>`; otherwise the `X-Dev-User` header, which only a
//! Development server trusts. See ADR 0004.

use crate::host_identity::{self, JoinState};
use crate::locator::{self, is_marketplace_url};
use reqwest::blocking::{Client, ClientBuilder, RequestBuilder, Response};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEV_USER_ENV: &str = "AGENT_PLUGINS_DEV_USER";
/// Comma-separated groups sent as `X-Dev-Groups` with the development header,
/// so team rules can be exercised where there is no domain.
pub const DEV_GROUPS_ENV: &str = "AGENT_PLUGINS_DEV_GROUPS";
/// Optional department sent as `X-Dev-Department` with the development header.
pub const DEV_DEPARTMENT_ENV: &str = "AGENT_PLUGINS_DEV_DEPARTMENT";
/// Optional job title sent as `X-Dev-Title` with the development header.
pub const DEV_TITLE_ENV: &str = "AGENT_PLUGINS_DEV_TITLE";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// A failed request is tried at most this many more times.
const RETRIES: u64 = 2;
/// The longest a retry waits, even when the server's `Retry-After` asks for more.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
/// Opening words of the message for a request that never reached the server.
pub const CONNECT_FAILURE: &str = "Could not connect to";
/// Closing words of the message for a request the server did not answer in time.
pub const TIMED_OUT: &str = "timed out";
/// Opening words of the message for an untrusted HTTPS certificate.
pub const TLS_CERT_UNTRUSTED: &str = "The security certificate of";
/// Marker for an HTTP 200 response whose Content-Type isn't JSON (proxy block / captive portal).
pub const PROXY_INTERCEPTION: &str =
    "instead of JSON (likely a proxy block or network sign-in page)";

static DEFAULT_TIMEOUT_SECS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Sets a process-wide default request deadline (from CLI `--timeout`),
/// honored by marketplace and artifact calls that don't pass an explicit timeout.
pub fn set_default_timeout(timeout: Option<Duration>) {
    use std::sync::atomic::Ordering;
    let secs = timeout.map_or(0, |d| d.as_secs().max(1));
    DEFAULT_TIMEOUT_SECS.store(secs, Ordering::Relaxed);
}

pub fn default_timeout_override() -> Option<Duration> {
    use std::sync::atomic::Ordering;
    let secs = DEFAULT_TIMEOUT_SECS.load(Ordering::Relaxed);
    (secs > 0).then(|| Duration::from_secs(secs))
}

fn effective_timeout(default: Duration) -> Duration {
    default_timeout_override().unwrap_or(default)
}

/// Shared network/transport failure classification used by `doctor` and `CliError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkFailureKind {
    Dns,
    TlsUntrustedCert,
    ProxyAuthRequired,
    ProxyInterception,
    ConnectFailed,
    Timeout,
    ServerError,
    ClientOutdated,
}

impl NetworkFailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dns => "dns",
            Self::TlsUntrustedCert => "tls_untrusted_cert",
            Self::ProxyAuthRequired => "proxy_auth_required",
            Self::ProxyInterception => "proxy_interception",
            Self::ConnectFailed => "connect_failed",
            Self::Timeout => "timeout",
            Self::ServerError => "server_error",
            Self::ClientOutdated => "client_outdated",
        }
    }
}

/// Classifies a marketplace transport or HTTP failure into a stable diagnostic
/// cause so `doctor` and CLI error handling share one source of truth.
pub fn classify_network_failure(status: Option<u16>, message: &str) -> Option<NetworkFailureKind> {
    let lower = message.to_ascii_lowercase();
    if status == Some(407)
        || message.contains("HTTP 407")
        || lower.contains("407 proxy")
        || lower.contains("proxy authentication required")
    {
        return Some(NetworkFailureKind::ProxyAuthRequired);
    }
    if status == Some(426) {
        return Some(NetworkFailureKind::ClientOutdated);
    }
    if status.is_some_and(|s| s >= 500 || s == 429)
        || crate::artifact::server_busy(message)
        || message.contains("answered HTTP 5")
        || message.contains("answered HTTP 429")
    {
        return Some(NetworkFailureKind::ServerError);
    }
    if message.contains(TLS_CERT_UNTRUSTED) {
        return Some(NetworkFailureKind::TlsUntrustedCert);
    }
    if message.contains(PROXY_INTERCEPTION) {
        return Some(NetworkFailureKind::ProxyInterception);
    }
    if lower.contains("dns error")
        || lower.contains("failed to lookup address")
        || lower.contains("name or service not known")
        || lower.contains("temporary failure in name resolution")
        || lower.contains("no such host is known")
        || lower.contains("nodename nor servname")
    {
        return Some(NetworkFailureKind::Dns);
    }
    if message.contains(TIMED_OUT)
        || lower.contains("timed out")
        || lower.contains("deadline has elapsed")
    {
        return Some(NetworkFailureKind::Timeout);
    }
    if message.contains(CONNECT_FAILURE)
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("unsuccessful tunnel")
    {
        return Some(NetworkFailureKind::ConnectFailed);
    }
    None
}

/// True when `content_type` is `application/json` or an `application/*+json`
/// media type. Captive portals and proxy block pages typically return
/// `text/html` with HTTP 200.
pub fn is_json_content_type(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|value| {
        value.split(';').next().is_some_and(|media| {
            let media = media.trim();
            media.eq_ignore_ascii_case("application/json")
                || (media.len() > "application/+json".len()
                    && media[..12].eq_ignore_ascii_case("application/")
                    && media[media.len() - 5..].eq_ignore_ascii_case("+json"))
        })
    })
}

pub fn proxy_interception_error(url: &str, content_type: Option<&str>) -> String {
    let ct = content_type.unwrap_or("an unknown content type");
    format!("{url} answered with {ct} {PROXY_INTERCEPTION}.")
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub server_version: String,
    pub minimum_client_version: String,
    pub latest_client_version: String,
    pub environment: String,
    #[serde(default)]
    pub auth_schemes: Vec<String>,
}

/// How the client identifies itself to the marketplace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthMode {
    /// Kerberos through SSPI; the value is the domain name.
    Negotiate(String),
    /// `X-Dev-User`, trusted only by a Development server.
    DevHeader(String),
    /// `Authorization: Bearer` with the token in `AGENT_PLUGINS_TOKEN`. Only
    /// its kind is kept here, so the token never reaches a log or a message.
    Token(TokenKind),
}

impl AuthMode {
    pub fn describe(&self) -> String {
        match self {
            AuthMode::Negotiate(domain) => format!("Windows authentication ({domain})"),
            AuthMode::DevHeader(account) => format!("development header as {account}"),
            AuthMode::Token(kind) => format!("{} from {TOKEN_ENV}", kind.describe()),
        }
    }
}

/// A bearer token for containers, CI, and sandbox VMs: a team's scoped
/// publish token (`ap_pub_…`), a read-only container token (`ap_read_…`), or
/// an OIDC / Entra workload identity token (a JWT).
pub const TOKEN_ENV: &str = "AGENT_PLUGINS_TOKEN";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Publish,
    Read,
    Oidc,
}

impl TokenKind {
    pub fn of(token: &str) -> Self {
        if token.starts_with("ap_pub_") {
            TokenKind::Publish
        } else if token.starts_with("ap_read_") {
            TokenKind::Read
        } else {
            TokenKind::Oidc
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            TokenKind::Publish => "team publish token",
            TokenKind::Read => "read-only token",
            TokenKind::Oidc => "OIDC token",
        }
    }
}

fn bearer_token() -> Option<String> {
    std::env::var(TOKEN_ENV)
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

/// Picks the identity mechanism for this host. `AGENT_PLUGINS_TOKEN` signs
/// in with that bearer token; else `AGENT_PLUGINS_DEV_USER` forces the
/// development header with that account; else the host's own sign-in.
pub fn auth_mode() -> AuthMode {
    if let Some(token) = bearer_token() {
        return AuthMode::Token(TokenKind::of(&token));
    }
    if let Ok(account) = std::env::var(DEV_USER_ENV) {
        if !account.trim().is_empty() {
            return AuthMode::DevHeader(account.trim().to_string());
        }
    }
    let identity = host_identity::current();
    match identity.join {
        JoinState::Domain(domain) => AuthMode::Negotiate(domain),
        JoinState::Cloud => AuthMode::Negotiate("Microsoft Entra ID".to_string()),
        JoinState::Workgroup | JoinState::NotApplicable => AuthMode::DevHeader(identity.account),
    }
}

/// Headers that identify the caller, or none when `url` is not the marketplace.
pub fn auth_headers(url: &str) -> Result<Vec<(&'static str, String)>, String> {
    if !is_marketplace_url(url) {
        return Ok(Vec::new());
    }
    match auth_mode() {
        AuthMode::Token(_) => Ok(bearer_token()
            .map(|token| vec![("Authorization", format!("Bearer {token}"))])
            .unwrap_or_default()),
        AuthMode::DevHeader(account) => {
            let mut headers = vec![("X-Dev-User", account)];
            for (env_var, header_name) in [
                (DEV_GROUPS_ENV, "X-Dev-Groups"),
                (DEV_DEPARTMENT_ENV, "X-Dev-Department"),
                (DEV_TITLE_ENV, "X-Dev-Title"),
            ] {
                if let Ok(value) = std::env::var(env_var) {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        headers.push((header_name, trimmed.to_string()));
                    }
                }
            }
            Ok(headers)
        }
        AuthMode::Negotiate(_) => {
            let host = url::Url::parse(url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(str::to_string))
                .ok_or_else(|| format!("{url} has no host."))?;
            match host_identity::negotiate_token(&host)? {
                Some(token) => Ok(vec![("Authorization", format!("Negotiate {token}"))]),
                None => Ok(vec![("X-Dev-User", host_identity::current().account)]),
            }
        }
    }
}

/// Attaches identity headers to a request for `url`.
pub fn authorize(builder: RequestBuilder, url: &str) -> Result<RequestBuilder, String> {
    let mut builder = builder;
    for (name, value) in auth_headers(url)? {
        builder = builder.header(name, value);
    }
    Ok(builder)
}

static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

pub fn client() -> Result<Client, String> {
    cached_client(&CLIENT, |builder| {
        builder
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(format!("agent-plugins/{CLIENT_VERSION}"))
            .build()
    })
}

/// A clone of the client in `slot`, built on first use, so requests share one
/// connection pool, certificate checks, and proxy lookup until
/// `reset_http_clients`.
pub fn cached_client(
    slot: &Mutex<Option<Client>>,
    build: impl FnOnce(ClientBuilder) -> reqwest::Result<Client>,
) -> Result<Client, String> {
    let mut slot = slot.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(client) = slot.as_ref() {
        return Ok(client.clone());
    }
    let client = build(Client::builder().use_preconfigured_tls(tls()?))
        .map_err(|error| format!("Could not create the HTTPS client: {error}"))?;
    *slot = Some(client.clone());
    Ok(client)
}

/// Certificate checks for every HTTPS client, done by the operating system as
/// a browser does them. A fresh Windows PC holds only a few root authorities
/// and fetches the rest the first time a chain needs one; reading the store
/// alone rejected such a server as untrusted until something else had fetched
/// its root.
pub fn tls() -> Result<rustls::ClientConfig, String> {
    use rustls_platform_verifier::BuilderVerifierExt;
    rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(BuilderVerifierExt::with_platform_verifier)
    .map(|builder| builder.with_no_client_auth())
    .map_err(|error| format!("Could not set up HTTPS certificate checks: {error}"))
}

/// Drops the cached clients, so the next request picks up proxy and
/// certificate changes. Each sync pass starts with this.
pub fn reset_http_clients() {
    for slot in [&CLIENT, &crate::artifact::CLIENT] {
        *slot.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

/// Sends a request, trying twice more when the server was not reached, timed
/// out, failed with 5xx, or answered 429. The wait doubles from one second and
/// honours `Retry-After` up to ten seconds. `request` builds each attempt anew,
/// so every attempt carries a fresh identity token.
pub fn send(
    url: &str,
    request: impl Fn() -> Result<RequestBuilder, String>,
) -> Result<Response, String> {
    let mut attempt = 0;
    loop {
        let outcome = request()?.send();
        let retry = match &outcome {
            Ok(response) => {
                let status = response.status();
                (status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS)
                    .then(|| retry_after(response.headers()))
            }
            // A refused certificate stays refused, so it is not worth a retry.
            Err(error) => ((error.is_connect() && refused_certificate(error).is_none())
                || error.is_timeout())
            .then_some(None),
        };
        match retry {
            Some(wait) if attempt < RETRIES => {
                attempt += 1;
                let backoff = Duration::from_secs(1 << (attempt - 1));
                std::thread::sleep(wait.unwrap_or(backoff).min(MAX_RETRY_WAIT));
            }
            _ => return outcome.map_err(|error| describe_error(url, &error)),
        }
    }
}

/// `Retry-After` as either delay seconds or an HTTP date.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    value
        .parse::<u64>()
        .ok()
        .or_else(|| parse_http_date(value).map(|at| at.saturating_sub(epoch_seconds_now())))
        .map(Duration::from_secs)
}

pub fn base_url() -> Result<&'static str, String> {
    locator::marketplace_base_url().ok_or_else(|| "No marketplace is configured.".to_string())
}

/// Server health plus the server's clock, for `doctor`.
#[derive(Clone, Debug)]
pub struct HealthProbe {
    pub health: Health,
    pub server_epoch_seconds: Option<u64>,
}

/// Single-shot unauthenticated `GET /api/health` probe with an explicit
/// deadline and structured [`ApiError`] reporting (for `doctor`).
pub fn fetch_health_probe(timeout: Duration) -> Result<HealthProbe, ApiError> {
    let url = format!("{}/api/health", base_url().map_err(ApiError::Transport)?);
    let client = client().map_err(ApiError::Transport)?;
    let response = client
        .get(&url)
        .timeout(timeout)
        .send()
        .map_err(|error| ApiError::Transport(describe_error(&url, &error)))?;
    if !response.status().is_success() {
        return Err(status_error(&url, response));
    }
    let server_epoch_seconds = response
        .headers()
        .get(reqwest::header::DATE)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_http_date);
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    if !is_json_content_type(content_type.as_deref()) {
        return Err(ApiError::Transport(proxy_interception_error(
            &url,
            content_type.as_deref(),
        )));
    }
    let health = response.json::<Health>().map_err(|error| {
        ApiError::Transport(format!(
            "{url} returned an unreadable health document: {error}"
        ))
    })?;
    Ok(HealthProbe {
        health,
        server_epoch_seconds,
    })
}

/// Fetches `/downloads/{path}` without signing in, so a helper the marketplace no longer serves
/// can still update. `None` means there is no such file.
pub fn fetch_download(path: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read as _;
    let url = format!("{}/downloads/{path}", base_url()?);
    let client = client()?;
    let response = client
        .get(&url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .map_err(|error| describe_error(&url, &error))?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(status_error(&url, response).message().to_string());
    }
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not download {url}: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{url} is larger than expected."));
    }
    Ok(Some(bytes))
}

/// Best-effort display metadata for the setup wizard and MCP search. Keep
/// these optional reads short and never retry while the user is waiting.
pub fn optional_metadata<T: serde::de::DeserializeOwned>(path: &str) -> Option<T> {
    let url = api_url(path).ok()?;
    let request = client().ok()?.get(&url).timeout(Duration::from_secs(2));
    authorize(request, &url)
        .ok()?
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()
}

/// The V2 API prefix every marketplace call but `/api/health` lives under.
pub const API_PREFIX: &str = "/api/v2";

/// A marketplace call that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// The server answered with an error status. `message` is its problem
    /// title (or the bare status), `body` what it sent.
    Status {
        status: u16,
        message: String,
        body: String,
    },
    /// No usable answer: not reached, timed out, a refused certificate, no
    /// marketplace configured, or an answer that could not be read.
    /// `artifact::is_unreachable` tells the first two apart.
    Transport(String),
}

impl ApiError {
    pub fn status(&self) -> Option<u16> {
        match self {
            ApiError::Status { status, .. } => Some(*status),
            ApiError::Transport(_) => None,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            ApiError::Status { message, .. } | ApiError::Transport(message) => message,
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl From<ApiError> for String {
    fn from(error: ApiError) -> Self {
        match error {
            ApiError::Status { message, .. } | ApiError::Transport(message) => message,
        }
    }
}

fn api_url(path: &str) -> Result<String, ApiError> {
    Ok(format!(
        "{}{API_PREFIX}/{}",
        base_url().map_err(ApiError::Transport)?,
        path.trim_start_matches('/')
    ))
}

/// The error for a failed answer, keeping its status and body.
fn status_error(url: &str, response: Response) -> ApiError {
    let status = response.status();
    let body = response.text().unwrap_or_default();
    ApiError::Status {
        status: status.as_u16(),
        message: problem_message(&body).unwrap_or_else(|| format!("{url} answered HTTP {status}.")),
        body,
    }
}

/// Calls `/api/v2/{path}` as the caller and returns the body of a successful
/// answer. A read is retried like every other request; a change is sent once,
/// so it never happens twice.
pub fn request(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<String, ApiError> {
    request_with_timeout(method, path, body, effective_timeout(REQUEST_TIMEOUT))
}

/// Calls `/api/v2/{path}` with an explicit request deadline.
pub fn request_with_timeout(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
    timeout: Duration,
) -> Result<String, ApiError> {
    send_api_request(method, path, body, timeout, true)
}

/// Calls `/api/v2/{path}` once (no retries) with an explicit request deadline,
/// for fast diagnostic probes like `doctor`.
pub fn request_once_with_timeout(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
    timeout: Duration,
) -> Result<String, ApiError> {
    send_api_request(method, path, body, timeout, false)
}

fn send_api_request(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
    timeout: Duration,
    retry_get: bool,
) -> Result<String, ApiError> {
    let url = api_url(path)?;
    let client = client().map_err(ApiError::Transport)?;
    let request = || {
        let mut request = client.request(method.clone(), &url).timeout(timeout);
        if let Some(body) = body {
            request = request.json(body);
        }
        authorize(request, &url)
    };
    let response = if retry_get && method == reqwest::Method::GET {
        send(&url, request).map_err(ApiError::Transport)?
    } else {
        request()
            .map_err(ApiError::Transport)?
            .send()
            .map_err(|error| ApiError::Transport(describe_error(&url, &error)))?
    };
    if !response.status().is_success() {
        return Err(status_error(&url, response));
    }
    if response.status() == StatusCode::NO_CONTENT {
        return Ok(String::new());
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let text = response
        .text()
        .map_err(|error| ApiError::Transport(describe_error(&url, &error)))?;
    if !text.trim().is_empty() && !is_json_content_type(content_type.as_deref()) {
        return Err(ApiError::Transport(proxy_interception_error(
            &url,
            content_type.as_deref(),
        )));
    }
    Ok(text)
}

/// [`request`], read as JSON.
pub fn request_json<T: serde::de::DeserializeOwned>(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<T, ApiError> {
    let text = request(method, path, body)?;
    serde_json::from_str(&text).map_err(|error| {
        ApiError::Transport(format!(
            "The marketplace answered {API_PREFIX}/{path} with something Agent Plugins can't read: {error}"
        ))
    })
}

/// Posts a multipart upload to `/api/v2/{path}` with an explicit deadline.
pub fn upload_with_timeout(
    path: &str,
    form: reqwest::blocking::multipart::Form,
    timeout: Duration,
) -> Result<(u16, String), ApiError> {
    let url = api_url(path)?;
    let client = Client::builder()
        .use_preconfigured_tls(tls().map_err(ApiError::Transport)?)
        .timeout(timeout)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(format!("agent-plugins/{CLIENT_VERSION}"))
        .build()
        .map_err(|error| {
            ApiError::Transport(format!("Could not create the HTTPS client: {error}"))
        })?;
    let response = authorize(client.post(&url), &url)
        .map_err(ApiError::Transport)?
        .header(reqwest::header::ACCEPT, "application/json")
        .multipart(form)
        .send()
        .map_err(|error| ApiError::Transport(describe_error(&url, &error)))?;
    if !response.status().is_success() {
        return Err(status_error(&url, response));
    }
    let status = response.status().as_u16();
    let body = response
        .text()
        .map_err(|error| ApiError::Transport(describe_error(&url, &error)))?;
    Ok((status, body))
}

/// A space's name, checked so it can go into a URL path.
pub fn namespace_path(namespace: &str) -> Result<&str, String> {
    crate::manifest::validate_source_id(namespace)
        .map(|()| namespace)
        .map_err(|_| format!("{namespace} is not a space name such as data-team."))
}

/// `ns` or `ns/id`, checked as marketplace names so it can go into a URL path.
pub fn target_path(target: &str) -> Result<&str, String> {
    let (namespace, id) = match target.split_once('/') {
        Some((namespace, id)) => (namespace, Some(id)),
        None => (target, None),
    };
    let valid = crate::manifest::validate_source_id(namespace).is_ok()
        && id.is_none_or(|id| crate::manifest::validate_package_id(id, "package").is_ok());
    if valid {
        Ok(target)
    } else {
        Err(format!(
            "{target} is not a marketplace name such as data-team or data-team/review."
        ))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientEvent {
    pub kind: String,
    pub occurred_at: String,
    pub client_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_build: Option<String>,
    pub agents: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_version: Option<String>,
    /// This computer's name, so one person's laptop and desktop count apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The version of each installed package that is up to date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_versions: Option<BTreeMap<String, String>>,
    /// What kind of machine sent it: `windows`, `windows-vdi`, `wsl`,
    /// `linux-container`, or `linux`.
    pub environment: String,
    /// The Agent Plugins program that sent it: `desktop` or `cli`.
    pub app: String,
}

impl ClientEvent {
    fn base(kind: &'static str, agents: Vec<String>) -> Self {
        let environment = crate::env::environment_kind().to_string();
        Self {
            kind: kind.to_string(),
            occurred_at: event_time(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default(),
            ),
            client_version: CLIENT_VERSION.to_string(),
            os_build: None,
            agents,
            installed: None,
            checks: None,
            setup: None,
            package_id: None,
            version: None,
            from_version: None,
            to_version: None,
            device: device_name(&environment),
            installed_versions: None,
            environment,
            app: calling_app().to_string(),
        }
    }

    pub fn disconnect() -> Self {
        Self::base("disconnect", Vec::new())
    }

    pub fn with_setup(
        mut self,
        paths: &crate::paths::SystemPaths,
        ledger: &crate::ledger::InstallationLedger,
    ) -> Self {
        self.setup = crate::application::setup_report(paths, ledger);
        self
    }

    pub fn heartbeat(
        agents: Vec<String>,
        installed: Vec<String>,
        installed_versions: BTreeMap<String, String>,
        checks: BTreeMap<String, String>,
    ) -> Self {
        let mut event = Self::base("heartbeat", agents);
        event.os_build = Some(os_build());
        event.installed = Some(installed);
        event.installed_versions = Some(installed_versions);
        event.checks = Some(checks);
        event
    }

    pub fn install(package_id: &str, version: Option<String>, agents: Vec<String>) -> Self {
        let mut event = Self::base("install", agents);
        event.package_id = Some(package_id.to_string());
        event.version = version;
        event
    }

    pub fn update(
        package_id: &str,
        from_version: Option<String>,
        to_version: Option<String>,
        agents: Vec<String>,
    ) -> Self {
        let mut event = Self::base("update", agents);
        event.package_id = Some(package_id.to_string());
        event.from_version = from_version;
        event.to_version = to_version;
        event
    }

    pub fn uninstall(package_id: &str, agents: Vec<String>) -> Self {
        let mut event = Self::base("uninstall", agents);
        event.package_id = Some(package_id.to_string());
        event
    }
}

/// The Agent Plugins program sending events.
pub fn calling_app() -> &'static str {
    "cli"
}

#[derive(Serialize)]
struct EventsBatch<'a> {
    events: &'a [serde_json::Value],
}

/// Posts one batch to `POST /api/v2/events`.
pub fn post_events(events: &[serde_json::Value]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    let url = format!("{}/api/v2/events", base_url()?);
    let response = authorize(client()?.post(&url), &url)?
        .json(&EventsBatch { events })
        .send()
        .map_err(|error| describe_error(&url, &error))?;
    if !response.status().is_success() {
        return Err(failure(&url, response));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    if !is_json_content_type(content_type) {
        return Err(format!(
            "{url} answered with a page that isn't the marketplace's receipt, such as a network sign-in page; the events are kept for the next sync."
        ));
    }
    Ok(())
}

static PENDING_REPORTS: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

/// Queues events in `state.db` and posts the outbox from a background
/// thread. Usage reporting never blocks or fails an operation; what cannot be
/// delivered waits for the next report. A short-lived process (the CLI) calls
/// [`flush_events`] before exiting so the report is not lost with it.
pub fn send_events_background(events: Vec<ClientEvent>) {
    if locator::marketplace_base_url().is_none() {
        return;
    }
    let Ok(paths) = crate::paths::SystemPaths::from_system() else {
        return;
    };
    let bodies = events
        .iter()
        .filter_map(|event| serde_json::to_value(event).ok())
        .collect::<Vec<_>>();
    if let Err(error) = crate::telemetry::queue(&paths, &bodies) {
        eprintln!("Could not queue usage events: {error}");
    }
    let spawned = std::thread::Builder::new()
        .name("marketplace-events".to_string())
        .spawn(move || {
            if let Err(error) = crate::telemetry::deliver(&paths, post_events) {
                eprintln!("Could not report usage to the marketplace; it will be retried: {error}");
            }
        });
    match spawned {
        Ok(handle) => {
            if let Ok(mut pending) = PENDING_REPORTS.lock() {
                pending.retain(|existing| !existing.is_finished());
                pending.push(handle);
            }
        }
        Err(error) => eprintln!("Could not start the usage reporter: {error}"),
    }
}

/// Waits for every in-flight usage report. Each report has its own request
/// timeout, so this returns within that bound.
pub fn flush_events() {
    let handles = match PENDING_REPORTS.lock() {
        Ok(mut pending) => std::mem::take(&mut *pending),
        Err(_) => return,
    };
    for handle in handles {
        let _ = handle.join();
    }
}

/// The message for a failed marketplace response: its problem document when
/// it sent one, otherwise the bare status.
pub fn failure(url: &str, response: Response) -> String {
    let status = response.status();
    problem_message(&response.text().unwrap_or_default())
        .unwrap_or_else(|| format!("{url} answered HTTP {status}."))
}

/// Reads an RFC 9457 problem document: its `title`, then its `detail` and each
/// validation error on their own lines. `None` when `body` has no title.
pub fn problem_message(body: &str) -> Option<String> {
    let problem = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let mut message = problem.get("title")?.as_str()?.to_string();
    if let Some(detail) = problem.get("detail").and_then(|value| value.as_str()) {
        message.push_str(&format!("\n  {detail}"));
    }
    for error in problem
        .get("errors")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
    {
        let path = error.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let text = error.get("message").and_then(|v| v.as_str()).unwrap_or("");
        message.push_str(&format!("\n  {path}: {text}"));
    }
    Some(message)
}

pub fn describe_error(url: &str, error: &reqwest::Error) -> String {
    // The server answered, so this is not being offline, and waiting fixes
    // nothing: someone has to correct the clock or trust the certificate.
    if let Some(reason) = refused_certificate(error) {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_string))
            .unwrap_or_else(|| url.to_string());
        return format!("The security certificate of {host} isn't trusted by this computer ({reason}). Check that the date and time on this computer are right. If they are, ask IT to add your network's certificate authority to this computer.");
    }
    let detail = causes(error);
    // A connect timeout is a connect failure first: the server was never reached.
    if error.is_connect() {
        format!("{CONNECT_FAILURE} {url}: {detail}")
    } else if error.is_timeout() {
        format!("{url} {TIMED_OUT}.")
    } else {
        format!("Request to {url} failed: {detail}")
    }
}

/// Each distinct message in the error's chain, outermost first. The outer
/// layers are generic ("client error (Connect)"); the cause a person can act
/// on, such as a refused connection or an unknown host, comes last.
fn causes(error: &reqwest::Error) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut next: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = next {
        let text = current.to_string();
        if !parts.iter().any(|part| part.contains(&text)) {
            parts.push(text);
        }
        next = current.source();
    }
    parts.join(": ")
}

/// Why the server's certificate was refused, when that is what failed.
fn refused_certificate(error: &reqwest::Error) -> Option<String> {
    match tls_error(error)? {
        rustls::Error::InvalidCertificate(reason) => Some(certificate_reason(reason)),
        _ => None,
    }
}

/// The TLS error in the chain. It arrives inside `io::Error`s, which may nest,
/// and whose `source()` skips the error they wrap, so those are unwrapped too.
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
        UnknownIssuer => "it comes from an authority this computer doesn't recognize".to_string(),
        Expired | ExpiredContext { .. } => "it has expired".to_string(),
        NotValidYet | NotValidYetContext { .. } => "it isn't valid yet".to_string(),
        NotValidForName | NotValidForNameContext { .. } => {
            "it was issued for a different server".to_string()
        }
        Revoked => "it has been revoked".to_string(),
        // Windows' verifier says why in its own words, which the wrapper would print as code.
        Other(other) => {
            let text = other.0.to_string();
            let plain = text.split(" (os error").next().unwrap_or(&text).trim();
            format!("it could not be verified: {plain}")
        }
        other => format!("it could not be verified: {other}"),
    }
}

pub fn os_build() -> String {
    #[cfg(windows)]
    {
        if let Ok(key) = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        {
            let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();
            let ubr: u32 = key.get_value("UBR").unwrap_or_default();
            if !build.is_empty() {
                return format!("windows/10.0.{build}.{ubr}");
            }
        }
        "windows".to_string()
    }
    #[cfg(not(windows))]
    {
        format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

fn device_scope(environment: &str) -> String {
    match environment {
        "windows" | "windows-vdi" => "windows".into(),
        "wsl" => std::env::var("WSL_DISTRO_NAME")
            .ok()
            .filter(|name| !name.trim().is_empty())
            .map_or_else(
                || "wsl".to_owned(),
                |name| format!("wsl:{}", name.trim().to_ascii_lowercase()),
            ),
        other => other.to_owned(),
    }
}

fn format_device_name(host: &str, environment: &str) -> String {
    let host = host.trim();
    let suffix = format!(":{}", device_scope(environment));
    if host.ends_with(&suffix) {
        host.to_string()
    } else {
        format!("{host}{suffix}")
    }
}

/// This computer's name, scoped by environment so Windows VDI and WSL on the
/// same machine do not overwrite each other's heartbeats.
pub fn device_name(environment: &str) -> Option<String> {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())?;
    Some(format_device_name(&host, environment))
}

pub fn epoch_seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// The server overlays only changes strictly newer than the last heartbeat.
// A quick approval can land in the same second as the review's heartbeat.
fn event_time(elapsed: Duration) -> String {
    let mut timestamp = rfc3339_from_epoch(elapsed.as_secs());
    timestamp.pop();
    format!("{timestamp}.{:06}Z", elapsed.subsec_micros())
}

/// RFC 3339 UTC timestamp with second precision.
pub fn rfc3339_now() -> String {
    rfc3339_from_epoch(epoch_seconds_now())
}

pub fn rfc3339_from_epoch(seconds: u64) -> String {
    let days = seconds / 86_400;
    let remainder = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        remainder / 3600,
        (remainder % 3600) / 60,
        remainder % 60
    )
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parses an RFC 7231 `Date` header (`Sat, 29 Aug 2026 03:06:17 GMT`) to epoch seconds.
pub fn parse_http_date(value: &str) -> Option<u64> {
    let parts = value.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 6 {
        return None;
    }
    let day = parts[1].parse::<i64>().ok()?;
    let month = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year = parts[3].parse::<i64>().ok()?;
    let mut clock = parts[4].split(':');
    let hour = clock.next()?.parse::<i64>().ok()?;
    let minute = clock.next()?.parse::<i64>().ok()?;
    let second = clock.next()?.parse::<i64>().ok()?;
    let days = days_from_civil(year, month, day);
    let total = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(total).ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Compares dotted numeric versions such as `0.1.0` and `0.2.1`.
pub fn version_less_than(left: &str, right: &str) -> bool {
    let parse = |value: &str| {
        value
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let (left, right) = (parse(left), parse(right));
    let length = left.len().max(right.len());
    for index in 0..length {
        let l = left.get(index).copied().unwrap_or(0);
        let r = right.get(index).copied().unwrap_or(0);
        if l != r {
            return l < r;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_json_receipt_counts_as_delivered_events() {
        assert!(is_json_content_type(Some(
            "application/json; charset=utf-8"
        )));
        assert!(!is_json_content_type(Some("text/html")));
        assert!(!is_json_content_type(None));
    }

    /// A self-signed certificate for localhost, trusted by nothing.
    const UNTRUSTED_CERT: &str = "MIIBmzCCAUGgAwIBAgIUIZ9hVrKfJCOuFKdb1Zd33iDfPtQwCgYIKoZIzj0EAwIwFDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MDkyNTIzMjQzMVoYDzIxMjYwOTAxMjMyNDMxWjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAARE7SSKUxTn0A8dvGU1K/qf/T9G72d0wm/uJv87lytJL0gPpV6hPx0tU5GDQCV0Oz2EHwYx1HQbYoODY/6ar6nbo28wbTAdBgNVHQ4EFgQUHk3lyxGNYjjzyehPdmOg7A4Oz3cwHwYDVR0jBBgwFoAUHk3lyxGNYjjzyehPdmOg7A4Oz3cwDwYDVR0TAQH/BAUwAwEB/zAaBgNVHREEEzARgglsb2NhbGhvc3SHBH8AAAEwCgYIKoZIzj0EAwIDSAAwRQIgemn/lCbAzkY29XruQGhqv6GODMc4LNqOyXtsi+IiyccCIQCmxyNRDAdG7pZ6zEhfzGvSlACSHd1Wh2ww6KZqY1HG4A==";
    const UNTRUSTED_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgVn0geI0c5K0ur9wiOznRIE+iSyRmDlk4mwQFBtIv7kShRANCAARE7SSKUxTn0A8dvGU1K/qf/T9G72d0wm/uJv87lytJL0gPpV6hPx0tU5GDQCV0Oz2EHwYx1HQbYoODY/6ar6nb";

    #[test]
    fn a_platform_verifier_reason_reads_as_words() {
        let windows = std::io::Error::other(
            "The signature of the certificate cannot be verified. (os error -2146869244)",
        );
        assert_eq!(
            certificate_reason(&rustls::CertificateError::Other(rustls::OtherError(
                std::sync::Arc::new(windows)
            ))),
            "it could not be verified: The signature of the certificate cannot be verified."
        );
    }

    #[test]
    fn an_untrusted_certificate_is_explained_not_reported_as_offline() {
        use base64::Engine as _;
        use std::io::{Read, Write};
        let decode = |text| {
            base64::engine::general_purpose::STANDARD
                .decode(text)
                .expect("der")
        };
        let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![decode(UNTRUSTED_CERT).into()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(decode(UNTRUSTED_KEY).into()),
        )
        .expect("server config");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!(
            "https://localhost:{}/api/health",
            listener.local_addr().expect("addr").port()
        );
        let accepted = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().expect("accept");
            let connection =
                rustls::ServerConnection::new(std::sync::Arc::new(config)).expect("tls");
            let mut stream = rustls::StreamOwned::new(connection, tcp);
            let _ = stream.read(&mut [0; 1]);
            let _ = stream.flush();
        });
        let client = Client::builder()
            .use_preconfigured_tls(tls().expect("tls"))
            .build()
            .expect("client");
        let error = client.get(&url).send().expect_err("untrusted");
        accepted.join().expect("server");
        let message = describe_error(&url, &error);
        assert!(
            message.starts_with(
                "The security certificate of localhost isn't trusted by this computer ("
            ),
            "{message}"
        );
    }

    #[test]
    fn formats_and_parses_dates() {
        assert_eq!(rfc3339_from_epoch(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_epoch(1_787_972_777), "2026-08-29T03:06:17Z");
        assert_eq!(
            parse_http_date("Sat, 29 Aug 2026 03:06:17 GMT"),
            Some(1_787_972_777)
        );
        assert_eq!(parse_http_date("nonsense"), None);
    }

    #[test]
    fn reads_problem_documents() {
        let body = r#"{"title":"The package failed validation.","detail":"Path: $.version","errors":[{"path":"version","message":"1.0.0-beta.1 is a pre-release."}]}"#;
        assert_eq!(
            problem_message(body).as_deref(),
            Some("The package failed validation.\n  Path: $.version\n  version: 1.0.0-beta.1 is a pre-release.")
        );
        assert_eq!(problem_message("<html>Bad gateway</html>"), None);
        assert_eq!(problem_message(r#"{"status":503}"#), None);
    }

    #[test]
    fn checks_names_for_url_paths() {
        assert_eq!(target_path("data-team/review"), Ok("data-team/review"));
        assert!(target_path("data-team/review/extra").is_err());
        assert!(target_path("../admin").is_err());
        assert!(namespace_path("data-team/review").is_err());
    }

    #[test]
    fn compares_versions() {
        assert!(version_less_than("0.1.0", "0.2.0"));
        assert!(version_less_than("0.1.0", "0.1.1"));
        assert!(!version_less_than("1.0.0", "0.9.9"));
        assert!(!version_less_than("1.0.0", "1.0.0"));
        assert!(version_less_than("1.0", "1.0.1"));
    }

    #[test]
    fn quick_approval_is_newer_than_the_review_heartbeat() {
        let heartbeat = event_time(Duration::from_micros(1_000_001));
        let approval = event_time(Duration::from_micros(1_900_000));
        assert_eq!(heartbeat, "1970-01-01T00:00:01.000001Z");
        assert!(approval > heartbeat);
    }

    #[test]
    fn stable_devices_across_sessions_and_event_types() {
        for env in ["windows", "windows-vdi"] {
            assert_eq!(format_device_name("CONTOSO", env), "CONTOSO:windows");
        }
        let wsl = format_device_name("CONTOSO", "wsl");
        assert!(wsl.starts_with("CONTOSO:wsl"));
        assert_eq!(format_device_name(&wsl, "wsl"), wsl);
        for event in [
            ClientEvent::heartbeat(vec![], vec![], BTreeMap::new(), BTreeMap::new()),
            ClientEvent::install("contoso/tool", None, vec![]),
            ClientEvent::update("contoso/tool", None, None, vec![]),
            ClientEvent::uninstall("contoso/tool", vec![]),
        ] {
            assert_eq!(event.device, device_name(&event.environment));
        }
    }

    #[test]
    fn dev_user_env_forces_the_development_header() {
        let headers = {
            std::env::set_var(DEV_USER_ENV, "TEST\\someone");
            std::env::set_var(DEV_GROUPS_ENV, " Platform Team,Ops ");
            std::env::set_var(DEV_DEPARTMENT_ENV, " Engineering ");
            std::env::set_var(DEV_TITLE_ENV, " Staff Engineer ");
            let headers = auth_headers(&format!("{}/api/me", locator::MARKETPLACE_URL));
            std::env::remove_var(DEV_USER_ENV);
            std::env::remove_var(DEV_GROUPS_ENV);
            std::env::remove_var(DEV_DEPARTMENT_ENV);
            std::env::remove_var(DEV_TITLE_ENV);
            headers
        }
        .expect("headers");
        assert_eq!(
            headers,
            vec![
                ("X-Dev-User", "TEST\\someone".to_string()),
                ("X-Dev-Groups", "Platform Team,Ops".to_string()),
                ("X-Dev-Department", "Engineering".to_string()),
                ("X-Dev-Title", "Staff Engineer".to_string()),
            ]
        );
        assert!(auth_headers("https://example.com/other.zip")
            .expect("headers")
            .is_empty());

        // One test, so no other test sees the token: it outranks the development header.
        let (headers, mode, elsewhere) = {
            std::env::set_var(DEV_USER_ENV, "TEST\\someone");
            std::env::set_var(TOKEN_ENV, " ap_pub_0123456789abcdef ");
            let headers = auth_headers(&format!("{}/api/v2/me", locator::MARKETPLACE_URL));
            let mode = auth_mode();
            let elsewhere = auth_headers("https://example.com/other.zip");
            std::env::remove_var(DEV_USER_ENV);
            std::env::remove_var(TOKEN_ENV);
            (headers, mode, elsewhere)
        };
        assert_eq!(
            headers.expect("headers"),
            vec![(
                "Authorization",
                "Bearer ap_pub_0123456789abcdef".to_string()
            )]
        );
        assert_eq!(mode, AuthMode::Token(TokenKind::Publish));
        assert!(!mode.describe().contains("ap_pub_"));
        // The token goes to the marketplace and nowhere else.
        assert!(elsewhere.expect("headers").is_empty());
        assert_eq!(TokenKind::of("ap_read_x"), TokenKind::Read);
        assert_eq!(TokenKind::of("eyJhbGciOi.x.y"), TokenKind::Oidc);
    }
}
