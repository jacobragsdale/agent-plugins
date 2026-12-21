//! Azure Blob Storage: a private container that holds one immutable block blob per
//! release, at the release's recorded `StoragePath` under an optional prefix.
//! PostgreSQL stays authoritative; blob version IDs play no part in choosing a release.

use super::LIMIT;
use crate::{Config, Error, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use bytes::Bytes;
use futures_util::TryStreamExt;
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{
    header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, IF_NONE_MATCH},
    Client, Method, Response, StatusCode,
};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{io::AsyncRead, sync::Mutex};
use tokio_util::io::StreamReader;
use url::Url;

const API_VERSION: &str = "2025-01-05";
const RESOURCE: &str = "https://storage.azure.com/";
const IMDS: &str = "http://169.254.169.254/metadata/identity/oauth2/token";
/// Requests per operation, counting the first, for throttling, server errors and dropped connections.
const ATTEMPTS: u32 = 3;

pub struct Blob {
    client: Client,
    container: Url,
    prefix: Vec<String>,
    auth: Auth,
    backoff: Duration,
}

enum Auth {
    /// Signs each request with the account key. Used with Azurite; production should use an identity.
    SharedKey {
        account: String,
        key: Vec<u8>,
    },
    Token(Tokens),
}

struct Tokens {
    client: Client,
    source: TokenSource,
    cache: Mutex<Option<(Instant, String)>>,
}

enum TokenSource {
    /// AKS workload identity: exchange the projected service account token for an Entra token.
    Workload {
        endpoint: Url,
        client_id: String,
        assertion: PathBuf,
    },
    /// Managed identity through IMDS, or through `IDENTITY_ENDPOINT` where the platform provides one.
    Managed {
        endpoint: Url,
        api_version: &'static str,
        header: Option<String>,
        client_id: Option<String>,
    },
}

struct Failure {
    error: Error,
    transient: bool,
}

impl Blob {
    pub fn new(config: &Config, client: Client) -> Result<Self> {
        let invalid = |message: &str| Error::internal(message.to_owned());
        let account_url = config
            .get("Storage__AccountUrl")
            .ok_or_else(|| invalid("Blob storage requires Storage__AccountUrl."))?;
        let mut container = Url::parse(account_url)
            .map_err(|_| invalid("Storage__AccountUrl must be an absolute URL."))?;
        if !matches!(container.scheme(), "https" | "http")
            || container.query().is_some()
            || container.fragment().is_some()
            || !container.username().is_empty()
            || container.password().is_some()
        {
            return Err(invalid(
                "Storage__AccountUrl must be an http(s) URL without credentials or a query string. SAS tokens are not supported.",
            ));
        }
        let name = config
            .get("Storage__Container")
            .ok_or_else(|| invalid("Blob storage requires Storage__Container."))?;
        if !container_name(name) {
            return Err(invalid(
                "Storage__Container must be 3-63 lowercase letters, digits or single hyphens.",
            ));
        }
        let prefix = config
            .get("Storage__Prefix")
            .unwrap_or("")
            .trim_matches('/');
        if !prefix.is_empty() && super::validate(prefix).is_err() {
            return Err(invalid("Storage__Prefix is not a valid blob path."));
        }
        let auth = match config
            .get("Storage__Credential")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("sharedkey") => {
                let account = config
                    .get("Storage__AccountName")
                    .map(str::to_owned)
                    .or_else(|| account_name(&container))
                    .ok_or_else(|| invalid("Set Storage__AccountName for this account URL."))?;
                let key = config
                    .get("Storage__AccountKey")
                    .ok_or_else(|| invalid("SharedKey requires Storage__AccountKey."))?;
                let key = STANDARD
                    .decode(key.trim())
                    .map_err(|_| invalid("Storage__AccountKey must be base64."))?;
                Auth::SharedKey { account, key }
            }
            Some("workloadidentity") => {
                let client_id = client_id(config)
                    .ok_or_else(|| invalid("WorkloadIdentity requires AZURE_CLIENT_ID."))?;
                let tenant = config
                    .get("Storage__TenantId")
                    .or_else(|| config.get("AZURE_TENANT_ID"))
                    .ok_or_else(|| invalid("WorkloadIdentity requires AZURE_TENANT_ID."))?;
                if tenant.is_empty()
                    || matches!(tenant, "." | "..")
                    || tenant.contains(['/', '\\', '?', '#', ':'])
                {
                    return Err(invalid("AZURE_TENANT_ID is not a valid tenant identifier."));
                }
                let assertion = config.get("AZURE_FEDERATED_TOKEN_FILE").ok_or_else(|| {
                    invalid("WorkloadIdentity requires AZURE_FEDERATED_TOKEN_FILE.")
                })?;
                let authority = config
                    .get("AZURE_AUTHORITY_HOST")
                    .unwrap_or("https://login.microsoftonline.com/");
                let endpoint = Url::parse(authority)
                    .and_then(|url| url.join(&format!("{tenant}/oauth2/v2.0/token")))
                    .map_err(|_| invalid("AZURE_AUTHORITY_HOST must be an absolute URL."))?;
                if endpoint.scheme() != "https" && !loopback(&endpoint) {
                    return Err(invalid(
                        "WorkloadIdentity requires an https AZURE_AUTHORITY_HOST.",
                    ));
                }
                Auth::Token(Tokens::new(
                    client.clone(),
                    TokenSource::Workload {
                        endpoint,
                        client_id,
                        assertion: assertion.into(),
                    },
                ))
            }
            Some("managedidentity") => {
                let (endpoint, api_version, header) = match (
                    config.get("IDENTITY_ENDPOINT"),
                    config.get("IDENTITY_HEADER"),
                ) {
                    (Some(endpoint), Some(header)) => {
                        (endpoint, "2019-08-01", Some(header.to_owned()))
                    }
                    _ => (IMDS, "2018-02-01", None),
                };
                let endpoint = Url::parse(endpoint)
                    .map_err(|_| invalid("IDENTITY_ENDPOINT must be an absolute URL."))?;
                if !matches!(endpoint.scheme(), "https" | "http") {
                    return Err(invalid("IDENTITY_ENDPOINT must be an http(s) URL."));
                }
                // The identity endpoint is link-local or loopback: never send it through a proxy.
                let identity_client = Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(2))
                    .timeout(Duration::from_secs(10))
                    .build()?;
                Auth::Token(Tokens::new(
                    identity_client,
                    TokenSource::Managed {
                        endpoint,
                        api_version,
                        header,
                        client_id: client_id(config),
                    },
                ))
            }
            Some(_) => {
                return Err(invalid(
                    "Storage__Credential must be WorkloadIdentity, ManagedIdentity or SharedKey.",
                ))
            }
            None => {
                return Err(invalid(
                    "Blob storage requires Storage__Credential (WorkloadIdentity, ManagedIdentity or SharedKey).",
                ))
            }
        };
        if matches!(auth, Auth::Token(_)) && container.scheme() != "https" && !loopback(&container)
        {
            return Err(invalid(
                "Identity credentials require an https Storage__AccountUrl.",
            ));
        }
        container
            .path_segments_mut()
            .map_err(|_| invalid("Storage__AccountUrl must be an absolute URL."))?
            .pop_if_empty()
            .push(name);
        Ok(Self {
            client,
            container,
            prefix: prefix
                .split('/')
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect(),
            auth,
            backoff: Duration::from_millis(500),
        })
    }

    /// The container URL, for startup logs. It never carries a secret.
    pub fn location(&self) -> String {
        let prefix = self.prefix.join("/");
        if prefix.is_empty() {
            self.container.to_string()
        } else {
            format!("{} (prefix {prefix}/)", self.container)
        }
    }

    pub async fn healthy(&self) -> bool {
        let mut url = self.container.clone();
        url.query_pairs_mut().append_pair("restype", "container");
        match self.send(Method::HEAD, &url, HeaderMap::new(), None).await {
            Ok(response) if response.status().is_success() => true,
            Ok(response) => {
                self.refusal("health", "", &response);
                false
            }
            Err(_) => false,
        }
    }

    pub async fn reader(&self, path: &str) -> Result<Box<dyn AsyncRead + Unpin + Send>> {
        let response = self
            .send(Method::GET, &self.blob_url(path)?, HeaderMap::new(), None)
            .await?;
        match response.status() {
            StatusCode::OK => {
                if response.content_length().is_some_and(|n| n > LIMIT as u64) {
                    return Err(Error::internal("Stored archive exceeds limit."));
                }
                let stream = response.bytes_stream().map_err(std::io::Error::other);
                Ok(Box::new(StreamReader::new(stream)))
            }
            StatusCode::NOT_FOUND if error_code(&response) == "BlobNotFound" => {
                Err(Error::not_found("Artifact"))
            }
            _ => Err(self.refusal("read", path, &response)),
        }
    }

    /// Create-only upload. An existing blob is never replaced: the caller gets a conflict and
    /// compares bytes, so a retried publish adopts its own earlier upload.
    pub async fn put(&self, path: &str, data: Vec<u8>) -> Result<()> {
        let md5 = STANDARD.encode(md5::Md5::digest(&data));
        let mut headers = HeaderMap::new();
        headers.insert("x-ms-blob-type", HeaderValue::from_static("BlockBlob"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/zip"));
        headers.insert(IF_NONE_MATCH, HeaderValue::from_static("*"));
        headers.insert("content-md5", header(&md5)?);
        headers.insert(
            "x-ms-meta-sha256",
            header(&hex::encode(Sha256::digest(&data)))?,
        );
        let response = self
            .send(
                Method::PUT,
                &self.blob_url(path)?,
                headers,
                Some(data.into()),
            )
            .await?;
        match response.status() {
            StatusCode::CREATED => {
                let stored = response
                    .headers()
                    .get("content-md5")
                    .and_then(|v| v.to_str().ok());
                if stored.is_some_and(|stored| stored != md5) {
                    return Err(Error::internal("Stored archive checksum mismatch."));
                }
                Ok(())
            }
            StatusCode::CONFLICT if error_code(&response) == "BlobAlreadyExists" => {
                Err(Error::conflict("Artifact already exists."))
            }
            StatusCode::PRECONDITION_FAILED => Err(Error::conflict("Artifact already exists.")),
            _ => Err(self.refusal("write", path, &response)),
        }
    }

    /// Idempotent: a blob that is already gone counts as deleted. A missing container does not.
    pub async fn delete(&self, path: &str) -> Result<()> {
        let mut headers = HeaderMap::new();
        headers.insert("x-ms-delete-snapshots", HeaderValue::from_static("include"));
        let response = self
            .send(Method::DELETE, &self.blob_url(path)?, headers, None)
            .await?;
        match response.status() {
            StatusCode::ACCEPTED => Ok(()),
            StatusCode::NOT_FOUND if error_code(&response) == "BlobNotFound" => Ok(()),
            _ => Err(self.refusal("delete", path, &response)),
        }
    }

    /// Development and tests only: create the container if it does not exist.
    pub async fn create_container(&self) -> Result<()> {
        let mut url = self.container.clone();
        url.query_pairs_mut().append_pair("restype", "container");
        let response = self.send(Method::PUT, &url, HeaderMap::new(), None).await?;
        match response.status() {
            StatusCode::CREATED => Ok(()),
            StatusCode::CONFLICT if error_code(&response) == "ContainerAlreadyExists" => Ok(()),
            _ => Err(self.refusal("create container", "", &response)),
        }
    }

    fn blob_url(&self, path: &str) -> Result<Url> {
        let mut url = self.container.clone();
        url.path_segments_mut()
            .map_err(|_| Error::internal("Invalid Storage__AccountUrl."))?
            .extend(
                self.prefix
                    .iter()
                    .map(String::as_str)
                    .chain(path.split('/')),
            );
        Ok(url)
    }

    /// Log the refusal with Azure's error code and request ID, and describe it without secrets.
    fn refusal(&self, operation: &'static str, path: &str, response: &Response) -> Error {
        let status = response.status().as_u16();
        let code = error_code(response);
        let request_id = response
            .headers()
            .get("x-ms-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        tracing::warn!(
            operation,
            path,
            status,
            code,
            request_id,
            "Azure Blob Storage refused the request"
        );
        let what = if code.is_empty() {
            format!("HTTP {status}")
        } else {
            format!("HTTP {status} {code}")
        };
        match status {
            401 | 403 => Error::new(502, format!("Azure Blob Storage denied access ({what}).")),
            408 | 429 | 500..=599 => {
                Error::new(503, format!("Azure Blob Storage is unavailable ({what})."))
            }
            _ => Error::new(
                502,
                format!("Azure Blob Storage rejected the request ({what})."),
            ),
        }
    }

    async fn send(
        &self,
        method: Method,
        url: &Url,
        headers: HeaderMap,
        body: Option<Bytes>,
    ) -> Result<Response> {
        let mut rejected = None;
        let mut attempt = 1;
        loop {
            match self
                .attempt(&method, url, &headers, body.as_ref(), rejected.as_deref())
                .await
            {
                Ok((response, token)) => {
                    let status = response.status();
                    // An expired or revoked token: fetch a fresh one once.
                    if status == StatusCode::UNAUTHORIZED && rejected.is_none() && token.is_some() {
                        rejected = token;
                        continue;
                    }
                    if transient(status) && attempt < ATTEMPTS {
                        tokio::time::sleep(self.backoff * attempt).await;
                        attempt += 1;
                        continue;
                    }
                    return Ok(response);
                }
                Err(failure) if failure.transient && attempt < ATTEMPTS => {
                    tokio::time::sleep(self.backoff * attempt).await;
                    attempt += 1;
                }
                Err(failure) => return Err(failure.error),
            }
        }
    }

    async fn attempt(
        &self,
        method: &Method,
        url: &Url,
        extra: &HeaderMap,
        body: Option<&Bytes>,
        rejected: Option<&str>,
    ) -> std::result::Result<(Response, Option<String>), Failure> {
        let mut headers = extra.clone();
        let fail = |error| Failure {
            error,
            transient: false,
        };
        headers.insert("x-ms-version", HeaderValue::from_static(API_VERSION));
        let date = chrono::Utc::now()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        headers.insert("x-ms-date", header(&date).map_err(fail)?);
        let request_id = uuid::Uuid::new_v4().to_string();
        headers.insert("x-ms-client-request-id", header(&request_id).map_err(fail)?);
        let (authorization, token) = match &self.auth {
            Auth::SharedKey { account, key } => {
                let length = body.map_or(0, Bytes::len);
                let canonical = string_to_sign(account, method, url, &headers, length);
                let mut mac = Hmac::<Sha256>::new_from_slice(key)
                    .map_err(|_| fail(Error::internal("Invalid Storage__AccountKey.")))?;
                mac.update(canonical.as_bytes());
                let signature = STANDARD.encode(mac.finalize().into_bytes());
                (format!("SharedKey {account}:{signature}"), None)
            }
            Auth::Token(tokens) => {
                let token = tokens.get(rejected).await?;
                (format!("Bearer {token}"), Some(token))
            }
        };
        let mut authorization = header(&authorization).map_err(fail)?;
        authorization.set_sensitive(true);
        headers.insert(AUTHORIZATION, authorization);
        let mut request = self
            .client
            .request(method.clone(), url.clone())
            .headers(headers);
        if let Some(body) = body {
            request = request.body(body.clone());
        }
        match request.send().await {
            Ok(response) => Ok((response, token)),
            Err(err) => {
                tracing::warn!(error = %err, request_id, "Azure Blob Storage request failed");
                Err(Failure {
                    error: Error::new(503, "Azure Blob Storage is unavailable."),
                    transient: true,
                })
            }
        }
    }
}

impl Tokens {
    fn new(client: Client, source: TokenSource) -> Self {
        Self {
            client,
            source,
            cache: Mutex::default(),
        }
    }

    async fn get(&self, rejected: Option<&str>) -> std::result::Result<String, Failure> {
        let mut cache = self.cache.lock().await;
        if let Some((until, token)) = &*cache {
            if *until > Instant::now() && rejected != Some(token.as_str()) {
                return Ok(token.clone());
            }
        }
        let request = match &self.source {
            TokenSource::Workload {
                endpoint,
                client_id,
                assertion,
            } => {
                // The projected token rotates, so read it for every exchange.
                let assertion = tokio::fs::read_to_string(assertion).await.map_err(|err| {
                    tracing::error!(error = %err, "Could not read AZURE_FEDERATED_TOKEN_FILE");
                    Failure {
                        error: Error::new(503, "Azure Blob Storage sign-in is unavailable."),
                        transient: false,
                    }
                })?;
                let form = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("client_id", client_id)
                    .append_pair("scope", &format!("{RESOURCE}.default"))
                    .append_pair("grant_type", "client_credentials")
                    .append_pair(
                        "client_assertion_type",
                        "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                    )
                    .append_pair("client_assertion", assertion.trim())
                    .finish();
                self.client
                    .post(endpoint.clone())
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(form)
            }
            TokenSource::Managed {
                endpoint,
                api_version,
                header,
                client_id,
            } => {
                let mut url = endpoint.clone();
                url.query_pairs_mut()
                    .append_pair("api-version", api_version)
                    .append_pair("resource", RESOURCE);
                if let Some(id) = client_id {
                    url.query_pairs_mut().append_pair("client_id", id);
                }
                let request = self.client.get(url).header("Metadata", "true");
                match header {
                    Some(value) => request.header("X-IDENTITY-HEADER", value),
                    None => request,
                }
            }
        };
        let unavailable = |transient| Failure {
            error: Error::new(503, "Azure Blob Storage sign-in is unavailable."),
            transient,
        };
        let response = request.send().await.map_err(|err| {
            tracing::warn!(error = %err, "Azure identity token request failed");
            unavailable(true)
        })?;
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        let parsed = status.is_success().then(|| parse_token(&body)).flatten();
        let Some((token, lifetime)) = parsed else {
            // Entra and IMDS error bodies carry codes and descriptions, never the credential.
            tracing::error!(
                status = status.as_u16(),
                error = %body["error"].as_str().unwrap_or(""),
                codes = %body["error_codes"],
                "Azure identity refused the token request"
            );
            return Err(if transient(status) {
                unavailable(true)
            } else {
                Failure {
                    error: Error::new(
                        502,
                        format!(
                            "Azure Blob Storage sign-in was refused (HTTP {}).",
                            status.as_u16()
                        ),
                    ),
                    transient: false,
                }
            });
        };
        let reuse = lifetime
            .saturating_sub(Duration::from_secs(300))
            .max(lifetime / 2);
        *cache = Some((Instant::now() + reuse, token.clone()));
        Ok(token)
    }
}

/// Token lifetimes arrive as numbers from Entra and as strings from IMDS.
fn parse_token(body: &serde_json::Value) -> Option<(String, Duration)> {
    let token = body["access_token"].as_str()?.to_owned();
    let number = |v: &serde_json::Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    let lifetime = number(&body["expires_in"])
        .or_else(|| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(number(&body["expires_on"])?.saturating_sub(now))
        })
        .unwrap_or(300);
    Some((token, Duration::from_secs(lifetime)))
}

/// Shared Key string-to-sign for service versions 2015-02-21 and later.
fn string_to_sign(
    account: &str,
    method: &Method,
    url: &Url,
    headers: &HeaderMap,
    length: usize,
) -> String {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    let length = if length == 0 {
        String::new()
    } else {
        length.to_string()
    };
    let mut out = format!(
        "{method}\n{}\n{}\n{length}\n{}\n{}\n\n{}\n{}\n{}\n{}\n{}\n",
        get("content-encoding"),
        get("content-language"),
        get("content-md5"),
        get("content-type"),
        get("if-modified-since"),
        get("if-match"),
        get("if-none-match"),
        get("if-unmodified-since"),
        get("range"),
    );
    let mut ms: Vec<(&str, &str)> = headers
        .iter()
        .filter(|(name, _)| name.as_str().starts_with("x-ms-"))
        .map(|(name, value)| (name.as_str(), value.to_str().unwrap_or("").trim()))
        .collect();
    ms.sort_unstable();
    for (name, value) in ms {
        out.push_str(&format!("{name}:{value}\n"));
    }
    out.push_str(&format!("/{account}{}", url.path()));
    let mut query: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.into_owned()))
        .collect();
    query.sort();
    for (name, value) in query {
        out.push_str(&format!("\n{name}:{value}"));
    }
    out
}

fn header(value: &str) -> Result<HeaderValue> {
    HeaderValue::from_str(value).map_err(|_| Error::internal("Invalid storage request header."))
}

fn error_code(response: &Response) -> &str {
    response
        .headers()
        .get("x-ms-error-code")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

fn transient(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
}

fn client_id(config: &Config) -> Option<String> {
    config
        .get("Storage__ClientId")
        .or_else(|| config.get("AZURE_CLIENT_ID"))
        .map(str::to_owned)
}

/// `https://<account>.blob.core.windows.net` or path-style `http://127.0.0.1:10000/<account>`.
fn account_name(url: &Url) -> Option<String> {
    if let Some(first) = url.path_segments().and_then(|mut s| s.next()) {
        if !first.is_empty() {
            return Some(first.to_owned());
        }
    }
    match url.host()? {
        url::Host::Domain(host) => host.split('.').next().map(str::to_owned),
        _ => None,
    }
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn container_name(name: &str) -> bool {
    (3..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_plugins_package::hash::sha256_hex;
    use axum::{
        extract::{Query, State},
        http::HeaderMap as Headers,
        response::IntoResponse,
        routing::{get, post},
        Router,
    };
    use std::{
        collections::HashMap,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    #[derive(Clone, Default)]
    struct Mock {
        tokens: Arc<AtomicUsize>,
        requests: Arc<AtomicUsize>,
        seen: Arc<std::sync::Mutex<Vec<String>>>,
    }

    async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, server)
    }

    fn store(settings: &[(&str, &str)]) -> Blob {
        let config = Config::test(settings);
        let client = Client::builder().no_proxy().build().unwrap();
        let mut blob = Blob::new(&config, client).unwrap();
        blob.backoff = Duration::from_millis(1);
        blob
    }

    fn azure_error(status: StatusCode, code: &'static str) -> axum::response::Response {
        (status, [("x-ms-error-code", code)], "").into_response()
    }

    #[tokio::test]
    async fn workload_identity_caches_the_token_and_refreshes_it_once_when_rejected() {
        let mock = Mock::default();
        let app = Router::new()
            .route(
                "/tenant-id/oauth2/v2.0/token",
                post(|State(m): State<Mock>, body: String| async move {
                    let form: HashMap<String, String> =
                        url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                    assert_eq!(form["client_assertion"], "projected-token");
                    assert_eq!(form["client_id"], "client-id");
                    assert_eq!(form["scope"], "https://storage.azure.com/.default");
                    assert_eq!(form["grant_type"], "client_credentials");
                    let n = m.tokens.fetch_add(1, Ordering::Relaxed) + 1;
                    axum::Json(serde_json::json!({"access_token": format!("token-{n}"), "expires_in": 3599}))
                }),
            )
            .route(
                "/acct/marketplace/root/team/greet/1.0.0.zip",
                get(|State(m): State<Mock>, h: Headers| async move {
                    m.requests.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(h["x-ms-version"], API_VERSION);
                    match h["authorization"].to_str().unwrap() {
                        "Bearer token-1" => {
                            azure_error(StatusCode::UNAUTHORIZED, "InvalidAuthenticationInfo")
                        }
                        "Bearer token-2" => "archive".into_response(),
                        other => panic!("unexpected {other}"),
                    }
                }),
            )
            .with_state(mock.clone());
        let (url, server) = serve(app).await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("token");
        std::fs::write(&file, "projected-token\n").unwrap();
        let blob = store(&[
            ("Storage__AccountUrl", &format!("{url}/acct")),
            ("Storage__Container", "marketplace"),
            ("Storage__Prefix", "/root/"),
            ("Storage__Credential", "WorkloadIdentity"),
            ("AZURE_CLIENT_ID", "client-id"),
            ("AZURE_TENANT_ID", "tenant-id"),
            ("AZURE_FEDERATED_TOKEN_FILE", file.to_str().unwrap()),
            ("AZURE_AUTHORITY_HOST", &url),
        ]);
        for _ in 0..2 {
            let mut data = String::new();
            let mut reader = blob.reader("team/greet/1.0.0.zip").await.unwrap();
            tokio::io::AsyncReadExt::read_to_string(&mut reader, &mut data)
                .await
                .unwrap();
            assert_eq!(data, "archive");
        }
        assert_eq!(mock.tokens.load(Ordering::Relaxed), 2);
        assert_eq!(mock.requests.load(Ordering::Relaxed), 3);
        server.abort();
    }

    #[tokio::test]
    async fn managed_identity_uses_the_platform_endpoint_and_string_expiry() {
        let mock = Mock::default();
        let app = Router::new()
            .route(
                "/msi/token",
                get(
                    |State(m): State<Mock>, h: Headers, Query(q): Query<HashMap<String, String>>| async move {
                        assert_eq!(h["x-identity-header"], "platform-secret");
                        assert_eq!(q["api-version"], "2019-08-01");
                        assert_eq!(q["resource"], "https://storage.azure.com/");
                        assert_eq!(q["client_id"], "user-assigned");
                        m.tokens.fetch_add(1, Ordering::Relaxed);
                        let on = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 3600;
                        axum::Json(serde_json::json!({"access_token": "mi-token", "expires_on": on.to_string()}))
                    },
                ),
            )
            .route(
                "/acct/marketplace",
                axum::routing::head(|h: Headers| async move {
                    assert_eq!(h["authorization"], "Bearer mi-token");
                    StatusCode::OK
                }),
            )
            .with_state(mock.clone());
        let (url, server) = serve(app).await;
        let blob = store(&[
            ("Storage__AccountUrl", &format!("{url}/acct/")),
            ("Storage__Container", "marketplace"),
            ("Storage__Credential", "managedidentity"),
            ("Storage__ClientId", "user-assigned"),
            ("IDENTITY_ENDPOINT", &format!("{url}/msi/token")),
            ("IDENTITY_HEADER", "platform-secret"),
        ]);
        assert!(blob.healthy().await);
        assert!(blob.healthy().await);
        assert_eq!(mock.tokens.load(Ordering::Relaxed), 1);
        server.abort();
    }

    #[test]
    fn imds_lifetimes_parse_from_strings() {
        let (token, lifetime) = parse_token(&serde_json::json!({
            "access_token": "t", "expires_in": "86399", "expires_on": "1"
        }))
        .unwrap();
        assert_eq!((token.as_str(), lifetime.as_secs()), ("t", 86399));
        assert!(parse_token(&serde_json::json!({"error": "invalid_request"})).is_none());
    }

    #[tokio::test]
    async fn refusals_are_reported_accurately_and_only_transient_failures_retry() {
        let mock = Mock::default();
        let app = Router::new()
            .fallback(
                |State(m): State<Mock>, request: axum::extract::Request| async move {
                    m.requests.fetch_add(1, Ordering::Relaxed);
                    let (parts, _) = request.into_parts();
                    m.seen
                        .lock()
                        .unwrap()
                        .push(format!("{} {}", parts.method, parts.uri.path()));
                    let h = &parts.headers;
                    assert!(h["authorization"]
                        .to_str()
                        .unwrap()
                        .starts_with("SharedKey acct:"));
                    match parts.uri.path() {
                        "/acct/marketplace/denied.zip" => {
                            azure_error(StatusCode::FORBIDDEN, "AuthorizationPermissionMismatch")
                        }
                        "/acct/marketplace/busy.zip" => {
                            azure_error(StatusCode::SERVICE_UNAVAILABLE, "ServerBusy")
                        }
                        "/acct/marketplace/gone.zip" => {
                            azure_error(StatusCode::NOT_FOUND, "BlobNotFound")
                        }
                        "/acct/marketplace/proxy.zip" => StatusCode::NOT_FOUND.into_response(),
                        "/acct/marketplace/exists.zip" => {
                            assert_eq!(h["if-none-match"], "*");
                            assert_eq!(h["x-ms-blob-type"], "BlockBlob");
                            assert_eq!(h["x-ms-meta-sha256"], sha256_hex(b"zip").as_str());
                            assert_eq!(
                                h["content-md5"],
                                STANDARD.encode(md5::Md5::digest(b"zip")).as_str()
                            );
                            azure_error(StatusCode::CONFLICT, "BlobAlreadyExists")
                        }
                        "/acct/marketplace/locked.zip" => {
                            azure_error(StatusCode::CONFLICT, "BlobImmutableDueToPolicy")
                        }
                        _ => azure_error(StatusCode::NOT_FOUND, "ContainerNotFound"),
                    }
                },
            )
            .with_state(mock.clone());
        let (url, server) = serve(app).await;
        let blob = store(&[
            ("Storage__AccountUrl", &format!("{url}/acct")),
            ("Storage__Container", "marketplace"),
            ("Storage__Credential", "SharedKey"),
            ("Storage__AccountKey", &STANDARD.encode(b"test-only-key")),
        ]);
        let status = |r: Result<_>| r.err().map(|e: Error| (e.status, e.title));

        let denied = status(blob.reader("denied.zip").await.map(|_| ())).unwrap();
        assert_eq!(denied.0, 502);
        assert!(
            denied.1.contains("AuthorizationPermissionMismatch"),
            "{}",
            denied.1
        );
        assert_eq!(status(blob.delete("denied.zip").await).unwrap().0, 502);
        assert_eq!(
            status(blob.put("denied.zip", b"zip".to_vec()).await)
                .unwrap()
                .0,
            502
        );
        assert_eq!(
            mock.requests.swap(0, Ordering::Relaxed),
            3,
            "no retry on refusal"
        );

        assert_eq!(
            status(blob.reader("busy.zip").await.map(|_| ())).unwrap().0,
            503
        );
        assert_eq!(mock.requests.swap(0, Ordering::Relaxed), ATTEMPTS as usize);

        assert_eq!(
            status(blob.reader("gone.zip").await.map(|_| ())).unwrap().0,
            404
        );
        assert!(blob.delete("gone.zip").await.is_ok());
        // Only Azure's own BlobNotFound means missing: a bare 404 or a missing container is a fault.
        assert_eq!(
            status(blob.reader("proxy.zip").await.map(|_| ()))
                .unwrap()
                .0,
            502
        );
        assert_eq!(
            status(blob.reader("other.zip").await.map(|_| ()))
                .unwrap()
                .0,
            502
        );
        assert_eq!(status(blob.delete("other.zip").await).unwrap().0, 502);
        assert!(!blob.healthy().await);

        assert_eq!(
            status(blob.put("exists.zip", b"zip".to_vec()).await)
                .unwrap()
                .0,
            409
        );
        assert_eq!(
            status(blob.put("locked.zip", b"zip".to_vec()).await)
                .unwrap()
                .0,
            502
        );
        assert!(mock
            .seen
            .lock()
            .unwrap()
            .contains(&"DELETE /acct/marketplace/gone.zip".to_owned()));
        server.abort();
    }

    #[test]
    fn configuration_is_complete_or_rejected() {
        let key = STANDARD.encode(b"k");
        let base = [
            (
                "Storage__AccountUrl",
                "https://contoso.blob.core.windows.net",
            ),
            ("Storage__Container", "marketplace"),
            ("Storage__Credential", "SharedKey"),
            ("Storage__AccountKey", key.as_str()),
        ];
        let build = |overrides: &[(&str, &str)]| {
            let mut config = Config::test(&base);
            config.extend(overrides);
            Blob::new(&config, Client::new()).map(|b| b.location())
        };
        assert_eq!(
            build(&[]).unwrap(),
            "https://contoso.blob.core.windows.net/marketplace"
        );
        assert_eq!(
            build(&[("Storage__Prefix", "a/b/")]).unwrap(),
            "https://contoso.blob.core.windows.net/marketplace (prefix a/b/)"
        );
        for broken in [
            ("Storage__AccountUrl", ""),
            ("Storage__AccountUrl", "contoso.blob.core.windows.net"),
            (
                "Storage__AccountUrl",
                "https://contoso.blob.core.windows.net/?sv=1&sig=x",
            ),
            ("Storage__AccountUrl", "ftp://contoso.blob.core.windows.net"),
            ("Storage__Container", ""),
            ("Storage__Container", "Market_Place"),
            ("Storage__Container", "a--b"),
            ("Storage__Prefix", "a/../b"),
            ("Storage__Credential", ""),
            ("Storage__Credential", "ConnectionString"),
            ("Storage__AccountKey", ""),
            ("Storage__AccountKey", "not base64!"),
        ] {
            assert!(build(&[broken]).is_err(), "{broken:?} should be rejected");
        }
        // Workload identity needs its injected settings, and bearer tokens never travel over plain http.
        assert!(build(&[("Storage__Credential", "WorkloadIdentity")]).is_err());
        let workload = [
            ("Storage__Credential", "WorkloadIdentity"),
            ("AZURE_CLIENT_ID", "c"),
            ("AZURE_TENANT_ID", "t"),
            ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token"),
        ];
        assert!(build(&workload).is_ok());
        let mut plain = workload.to_vec();
        plain.push(("Storage__AccountUrl", "http://storage.contoso.test/acct"));
        assert!(build(&plain).is_err());
        let mut plain_authority = workload.to_vec();
        plain_authority.push(("AZURE_AUTHORITY_HOST", "http://login.contoso.test/"));
        assert!(build(&plain_authority).is_err());
        for bad_tenant in ["a/b", "..", "https://evil.test"] {
            let mut bad = workload.to_vec();
            bad.push(("AZURE_TENANT_ID", bad_tenant));
            assert!(build(&bad).is_err(), "{bad_tenant} should be rejected");
        }
        assert!(build(&[("Storage__Credential", "ManagedIdentity")]).is_ok());
        assert!(build(&[
            ("Storage__Credential", "ManagedIdentity"),
            ("IDENTITY_ENDPOINT", "file:///etc/passwd"),
            ("IDENTITY_HEADER", "secret"),
        ])
        .is_err());
    }

    #[test]
    fn account_names_come_from_the_host_or_the_emulator_path() {
        let name = |u: &str| account_name(&Url::parse(u).unwrap());
        assert_eq!(
            name("https://contoso.blob.core.windows.net").as_deref(),
            Some("contoso")
        );
        assert_eq!(
            name("http://127.0.0.1:10000/devstoreaccount1").as_deref(),
            Some("devstoreaccount1")
        );
        assert_eq!(name("http://127.0.0.1:10000/"), None);
    }
}
